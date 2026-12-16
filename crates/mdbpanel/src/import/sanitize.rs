//! A streaming SQL filter that sits between an imported dump and the `mariadb` client.
//!
//! It exists for two reasons:
//!
//! * **Compatibility.** Dumps from MySQL 8 contain things MariaDB mishandles: `/*!80016 … */`
//!   comments (MariaDB would *run* them), `utf8mb4_0900_*` collations, `DEFINER=` users that
//!   do not exist here, and a source database name that must become the target's name.
//! * **Safety.** The `mariadb` client obeys `\!`, `system` and `source` found in its input
//!   (it would run shell commands as the panel's user), and a dump can contain `GRANT`,
//!   `LOAD DATA`, `SELECT … INTO OUTFILE`, writes to the `mysql` schema and so on.
//!   Those are removed or refused before they reach the client.
//!
//! The filter is a lexer, not a regex: it knows strings, comments, backtick identifiers and
//! `DELIMITER` blocks, so row data is never altered and nothing is "found" inside a string.
//! It works on arbitrary chunks (feeding one byte at a time gives identical output) and keeps
//! the line count of the original so the client's "error at line N" still points at the file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone)]
pub enum DefinerPolicy {
    /// Leave `DEFINER=` alone.
    Keep,
    /// Remove it (the importing account becomes the definer).
    Strip,
    Replace { user: String, host: String },
    /// Keep a definer that exists on this server, replace any other with `fallback`.
    KeepKnown { known: HashSet<(String, String)>, fallback: (String, String) },
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Map MySQL 8 `utf8mb4_0900_*` collations to ones MariaDB has.
    pub fix_collations: bool,
    /// Drop `/*!80000 … */` … `/*!99999 … */` comments (MySQL 8+ only; MariaDB would execute them).
    pub strip_new_version_comments: bool,
    pub definer: DefinerPolicy,
    /// Single-database mode: `USE`, `CREATE/DROP DATABASE` are removed, the connection's default
    /// database is the target.
    pub single_target: bool,
    /// source database → target database (qualified names `db`.`t` and, in multi mode, `USE`/`CREATE DATABASE`).
    pub rename: HashMap<String, String>,
    /// Multi-database mode: source databases the file may use.
    pub allowed_dbs: HashSet<String>,
    /// Silently drop GRANT/REVOKE/CREATE USER/… (otherwise they are passed through).
    pub drop_account_statements: bool,
    /// Scan mode: record problems and carry on instead of stopping at the first one.
    pub collect_violations: bool,
    /// With autocommit off, add `COMMIT;` after an INSERT once this many bytes were written since
    /// the last one (0 = never). One transaction per megabyte-sized INSERT is slow, especially on
    /// Galera where every commit waits for the other nodes.
    pub commit_every_bytes: usize,
}

impl Config {
    /// What a scan uses: change nothing, collect everything.
    pub fn scan() -> Self {
        Self {
            fix_collations: true,
            strip_new_version_comments: true,
            definer: DefinerPolicy::Keep,
            single_target: true,
            rename: HashMap::new(),
            allowed_dbs: HashSet::new(),
            drop_account_statements: true,
            collect_violations: true,
            commit_every_bytes: 0,
        }
    }
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct Report {
    pub statements: u64,
    /// What was removed, by kind ("grant", "use", "drop database", …).
    pub dropped: BTreeMap<String, u64>,
    pub version_comments_removed: u64,
    /// Collation name → how many times it was replaced.
    pub collations: BTreeMap<String, u64>,
    pub definers_rewritten: u64,
    pub definers: BTreeSet<String>,
    pub databases: BTreeSet<String>,
    pub warnings: BTreeMap<String, u64>,
    pub violations: Vec<String>,
}

#[derive(Debug)]
pub struct Violation(pub String);

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type R = Result<(), Violation>;

const SYSTEM_DBS: [&str; 4] = ["mysql", "information_schema", "performance_schema", "sys"];
const CLIENT_COMMANDS: [&str; 23] = [
    "source", "system", "tee", "notee", "pager", "nopager", "edit", "ego", "exit", "quit", "rehash", "connect", "charset", "prompt", "print", "warnings", "nowarning", "status", "clear", "go", "help", "resetconnection", "\\",
];
const WARN_WORDS: [(&str, &str); 5] = [
    ("srid", "uses SRID on spatial columns, which MariaDB does not support"),
    ("secondary_engine", "uses SECONDARY_ENGINE (MySQL HeatWave)"),
    ("engine_attribute", "uses ENGINE_ATTRIBUTE (MySQL only)"),
    ("secondary_engine_attribute", "uses SECONDARY_ENGINE_ATTRIBUTE (MySQL only)"),
    ("autoextend_size", "uses AUTOEXTEND_SIZE (MySQL only)"),
];

/// Map a MySQL 8 collation to the closest MariaDB one.
pub fn map_collation(lc: &str) -> Option<&'static str> {
    if !lc.contains("_0900_") && !lc.ends_with("_0900") {
        return None;
    }
    if !lc.starts_with("utf8mb4_") {
        return None;
    }
    Some(if lc.ends_with("_bin") || lc.ends_with("_as_cs") || lc.contains("_as_cs_") { "utf8mb4_bin" } else { "utf8mb4_unicode_ci" })
}

pub struct Sanitizer {
    lex: Lex,
    tx: Tx,
}

impl Sanitizer {
    pub fn new(cfg: Config) -> Self {
        Self { lex: Lex::default(), tx: Tx::new(cfg) }
    }

    /// Process a chunk; the filtered text is appended to `out`.
    pub fn feed(&mut self, data: &[u8], out: &mut Vec<u8>) -> R {
        let r = self.lex.feed(data, &mut self.tx);
        out.append(&mut self.tx.out);
        r
    }

    pub fn finish(&mut self, out: &mut Vec<u8>) -> R {
        let r = self.lex.finish(&mut self.tx);
        out.append(&mut self.tx.out);
        r
    }

    pub fn report(&self) -> &Report {
        &self.tx.rep
    }
}

// ============================================================ lexer

#[derive(Default, PartialEq, Clone, Copy)]
enum Mode {
    #[default]
    Normal,
    Str(u8),
    Ident,
    Line,
    Block,
    Drop,
}

#[derive(Default)]
struct Lex {
    mode: Mode,
    esc: bool,
    star: bool,
    word: Vec<u8>,
    ident: Vec<u8>,
    ident_bt: bool,
    ident_hold: Option<Vec<u8>>,
    pre: Vec<u8>,
    exec_depth: u32,
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c)
}

impl Lex {
    fn feed(&mut self, data: &[u8], tx: &mut Tx) -> R {
        let n = data.len();
        let mut i = 0;
        while i < n {
            match self.mode {
                Mode::Str(q) => {
                    let start = i;
                    let mut mode_normal = false;
                    while i < n {
                        let c = data[i];
                        i += 1;
                        if self.esc {
                            self.esc = false;
                        } else if c == b'\\' {
                            self.esc = true;
                        } else if c == q {
                            mode_normal = true;
                            break;
                        }
                    }
                    tx.string(&data[start..i])?;
                    if mode_normal {
                        self.mode = Mode::Normal;
                    }
                }
                Mode::Line => {
                    let start = i;
                    while i < n && data[i] != b'\n' {
                        i += 1;
                    }
                    tx.comment(&data[start..i])?;
                    if i < n {
                        // the newline ends the comment
                        i += 1;
                        self.mode = Mode::Normal;
                        tx.ws(b"\n")?;
                    }
                }
                Mode::Block | Mode::Drop => {
                    let start = i;
                    let mut done = false;
                    while i < n {
                        let c = data[i];
                        i += 1;
                        if self.star && c == b'/' {
                            done = true;
                            break;
                        }
                        self.star = c == b'*';
                    }
                    if self.mode == Mode::Drop {
                        tx.dropped(&data[start..i]);
                    } else {
                        tx.comment(&data[start..i])?;
                    }
                    if done {
                        self.star = false;
                        self.mode = Mode::Normal;
                    }
                }
                Mode::Ident => {
                    let b = data[i];
                    i += 1;
                    if self.ident_bt {
                        self.ident_bt = false;
                        if b == b'`' {
                            self.ident.extend_from_slice(b"``");
                            continue;
                        }
                        // the previous backtick closed the identifier
                        self.mode = Mode::Normal;
                        self.ident_hold = Some(std::mem::take(&mut self.ident));
                        self.normal(b, tx)?;
                    } else if b == b'`' {
                        self.ident_bt = true;
                    } else {
                        self.ident.push(b);
                        if self.ident.len() > 1024 {
                            return Err(Violation("an identifier is longer than 1 KB; this does not look like SQL".into()));
                        }
                    }
                }
                Mode::Normal => {
                    let b = data[i];
                    i += 1;
                    self.normal(b, tx)?;
                }
            }
        }
        Ok(())
    }

    fn flush_ident(&mut self, next: u8, tx: &mut Tx) -> R {
        if let Some(id) = self.ident_hold.take() {
            tx.ident(&id, next == b'.')?;
        }
        Ok(())
    }

    fn flush_word(&mut self, next: u8, tx: &mut Tx) -> R {
        if !self.word.is_empty() {
            let w = std::mem::take(&mut self.word);
            tx.word(&w, next)?;
        }
        Ok(())
    }

    fn normal(&mut self, b: u8, tx: &mut Tx) -> R {
        // Sequences that start with '-', '/' or '*' need the next byte to be understood.
        if !self.pre.is_empty() {
            let p = self.pre.clone();
            match p.as_slice() {
                b"-" => {
                    if b == b'-' {
                        self.pre.push(b);
                        return Ok(());
                    }
                    self.pre.clear();
                    tx.other(b'-')?;
                }
                b"--" => {
                    self.pre.clear();
                    if is_ws(b) || b < 0x20 {
                        tx.comment(b"--")?;
                        self.mode = Mode::Line;
                        // the byte right after "--" belongs to the comment (or ends it)
                        if b == b'\n' {
                            self.mode = Mode::Normal;
                            tx.ws(b"\n")?;
                        } else {
                            tx.comment(&[b])?;
                        }
                        return Ok(());
                    }
                    tx.other(b'-')?;
                    tx.other(b'-')?;
                }
                b"/" => {
                    if b == b'*' {
                        self.pre.push(b);
                        return Ok(());
                    }
                    self.pre.clear();
                    tx.other(b'/')?;
                }
                b"*" => {
                    self.pre.clear();
                    if b == b'/' && self.exec_depth > 0 {
                        self.exec_depth = 0;
                        return tx.exec_close();
                    }
                    tx.other(b'*')?;
                }
                _ => {
                    // inside "/*", "/*!", "/*M", "/*M!" + digits
                    let l = self.pre.len();
                    let digits = self.pre.iter().skip(2).filter(|c| c.is_ascii_digit()).count();
                    let bang = self.pre.contains(&b'!');
                    if l == 2 && (b == b'!' || b == b'M') {
                        self.pre.push(b);
                        return Ok(());
                    }
                    if l == 3 && self.pre[2] == b'M' && b == b'!' {
                        self.pre.push(b);
                        return Ok(());
                    }
                    if bang && b.is_ascii_digit() && digits < 6 {
                        self.pre.push(b);
                        return Ok(());
                    }
                    let pre = std::mem::take(&mut self.pre);
                    if bang {
                        let version: u32 = std::str::from_utf8(&pre).unwrap_or("").chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
                        let mariadb_only = pre.contains(&b'M');
                        if version >= 999999 {
                            // `/*M!999999\- enable the sandbox mode */`: a version no server has reached, so it is a plain comment
                            tx.comment(&pre)?;
                            self.mode = Mode::Block;
                        } else if tx.cfg.strip_new_version_comments && !mariadb_only && (80000..100000).contains(&version) {
                            tx.drop_comment_open(&pre);
                            self.mode = Mode::Drop;
                        } else {
                            tx.exec_open(&pre)?;
                            self.exec_depth = 1;
                        }
                    } else {
                        tx.comment(&pre)?;
                        self.mode = Mode::Block;
                    }
                    return self.reprocess(b, tx);
                }
            }
            // fell through: the pending bytes were flushed as ordinary punctuation
        }

        self.flush_ident(b, tx)?;
        if is_word(b) {
            self.word.push(b);
            if self.word.len() > 4096 {
                return Err(Violation("a word is longer than 4 KB; this does not look like SQL".into()));
            }
            return Ok(());
        }
        self.flush_word(b, tx)?;
        match b {
            b'\'' | b'"' => {
                self.mode = Mode::Str(b);
                self.esc = false;
                tx.string(&[b])
            }
            b'`' => {
                self.mode = Mode::Ident;
                self.ident.clear();
                self.ident_bt = false;
                Ok(())
            }
            b'#' => {
                self.mode = Mode::Line;
                tx.comment(b"#")
            }
            b'-' | b'/' => {
                self.pre.push(b);
                Ok(())
            }
            b'*' if self.exec_depth > 0 => {
                self.pre.push(b);
                Ok(())
            }
            _ if is_ws(b) => tx.ws(&[b]),
            _ => tx.other(b),
        }
    }

    /// Handle `b` again in whatever mode the lexer just entered.
    fn reprocess(&mut self, b: u8, tx: &mut Tx) -> R {
        let one = [b];
        self.feed(&one, tx)
    }

    fn finish(&mut self, tx: &mut Tx) -> R {
        if self.ident_bt || self.mode == Mode::Ident {
            let id = std::mem::take(&mut self.ident);
            self.ident_hold = Some(id);
            self.mode = Mode::Normal;
        }
        self.flush_ident(0, tx)?;
        self.flush_word(0, tx)?;
        let pre = std::mem::take(&mut self.pre);
        for b in pre {
            tx.other(b)?;
        }
        tx.finish()
    }
}

// ============================================================ transformer

#[derive(PartialEq, Clone, Copy)]
enum DbSlot {
    None,
    Use,
    Create,
}

struct Tx {
    cfg: Config,
    rep: Report,
    out: Vec<u8>,
    held: Vec<u8>,
    undecided: bool,
    words: Vec<String>,
    has_content: bool,
    skipping: bool,
    skipped_nl: usize,
    delim: Vec<u8>,
    dpend: Vec<u8>,
    delim_new: Option<Vec<u8>>,
    since_commit: usize,
    def: Option<Vec<u8>>,
    def_word: Vec<u8>,
    slot: DbSlot,
}

fn lower(w: &[u8]) -> String {
    if w.len() > 64 {
        return String::new();
    }
    String::from_utf8_lossy(w).to_ascii_lowercase()
}

fn count_nl(b: &[u8]) -> usize {
    b.iter().filter(|c| **c == b'\n').count()
}

impl Tx {
    fn new(cfg: Config) -> Self {
        Self {
            cfg,
            rep: Report::default(),
            out: Vec::new(),
            held: Vec::new(),
            undecided: true,
            words: Vec::new(),
            has_content: false,
            skipping: false,
            skipped_nl: 0,
            delim: b";".to_vec(),
            dpend: Vec::new(),
            delim_new: None,
            since_commit: 0,
            def: None,
            def_word: Vec::new(),
            slot: DbSlot::None,
        }
    }

    fn violate(&mut self, msg: String) -> R {
        if self.cfg.collect_violations {
            if self.rep.violations.len() < 100 && !self.rep.violations.contains(&msg) {
                self.rep.violations.push(msg);
            }
            Ok(())
        } else {
            Err(Violation(msg))
        }
    }

    fn new_stmt(&mut self) {
        self.held.clear();
        self.undecided = true;
        self.words.clear();
        self.has_content = false;
        self.skipping = false;
        self.skipped_nl = 0;
        self.slot = DbSlot::None;
    }

    fn put(&mut self, b: &[u8], content: bool) {
        if self.skipping {
            self.skipped_nl += count_nl(b);
            return;
        }
        if content {
            self.has_content = true;
        }
        if self.undecided {
            self.held.extend_from_slice(b);
            if self.held.len() > 8192 {
                self.decide_keep();
            }
        } else {
            self.out.extend_from_slice(b);
            self.since_commit += b.len();
        }
    }

    fn decide_keep(&mut self) {
        if self.undecided {
            self.undecided = false;
            let h = std::mem::take(&mut self.held);
            self.since_commit += h.len();
            self.out.extend_from_slice(&h);
        }
    }

    fn decide_skip(&mut self, kind: &str) {
        self.undecided = false;
        self.skipping = true;
        self.skipped_nl += count_nl(&self.held);
        self.held.clear();
        *self.rep.dropped.entry(kind.to_string()).or_insert(0) += 1;
        self.has_content = true;
    }

    /// Decide what to do with the statement once its first one or two words are known.
    fn on_head(&mut self) -> R {
        if !self.undecided || self.words.is_empty() {
            return Ok(());
        }
        let w0 = self.words[0].clone();
        let w1 = self.words.get(1).cloned();
        let drop_acct = self.cfg.drop_account_statements;
        if CLIENT_COMMANDS.contains(&w0.as_str()) {
            self.violate(format!("the file contains the client command '{w0}', which could run commands on this server"))?;
            self.decide_keep();
            return Ok(());
        }
        match w0.as_str() {
            "delimiter" => {
                self.decide_keep();
                self.delim_new = Some(Vec::new());
                return Ok(());
            }
            "use" => {
                self.decide_skip("use");
                self.slot = DbSlot::Use;
                return Ok(());
            }
            "grant" | "revoke" if drop_acct => {
                self.decide_skip(&w0);
                return Ok(());
            }
            "flush" | "reset" | "purge" => {
                self.decide_skip(&w0);
                return Ok(());
            }
            "shutdown" | "kill" | "install" | "uninstall" | "binlog" | "load" => {
                self.violate(format!("the file contains a {} statement, which is not allowed in an import", w0.to_uppercase()))?;
                self.decide_keep();
                return Ok(());
            }
            "create" | "drop" | "alter" | "rename" | "set" | "start" | "stop" | "change" => {}
            _ => {
                self.decide_keep();
                return Ok(());
            }
        }
        let Some(w1) = w1 else { return Ok(()) };
        let is_db = matches!(w1.as_str(), "database" | "schema");
        let account = matches!(w1.as_str(), "user" | "role");
        match (w0.as_str(), w1.as_str()) {
            ("create", _) if is_db => {
                if self.cfg.single_target {
                    self.decide_skip("create database");
                    self.slot = DbSlot::Create;
                } else {
                    self.decide_keep();
                    self.slot = DbSlot::Create;
                }
            }
            ("drop", _) if is_db => self.decide_skip("drop database"),
            ("alter", _) if is_db => self.decide_skip("alter database"),
            ("create" | "drop" | "alter" | "rename", _) if account && drop_acct => self.decide_skip("account statements"),
            ("create" | "alter" | "drop", "server") => {
                self.violate(format!("the file contains {} SERVER, which is not allowed", w0.to_uppercase()))?;
                self.decide_keep();
            }
            ("set", "password") | ("set", "default") if drop_acct => self.decide_skip("account statements"),
            ("set", "global" | "persist" | "persist_only") => self.decide_skip("set global"),
            ("start" | "stop", "slave" | "replica" | "all") | ("change", "master" | "replication") => self.decide_skip("replication control"),
            _ => self.decide_keep(),
        }
        Ok(())
    }

    // ---- database names in USE / CREATE DATABASE

    fn capture_db(&mut self, name: &[u8], raw: &[u8]) -> R {
        let slot = self.slot;
        self.slot = DbSlot::None;
        let name = String::from_utf8_lossy(name).to_string();
        let lname = name.to_ascii_lowercase();
        self.rep.databases.insert(name.clone());
        if SYSTEM_DBS.contains(&lname.as_str()) {
            self.violate(format!("the file uses the system database '{name}'"))?;
        }
        if self.cfg.single_target {
            // removed; nothing to emit
            return Ok(());
        }
        if !self.cfg.allowed_dbs.contains(&name) {
            self.violate(format!("the file uses database '{name}', which was not selected for import"))?;
            if slot == DbSlot::Create {
                self.put(raw, true);
            }
            return Ok(());
        }
        let target = self.cfg.rename.get(&name).cloned().unwrap_or(name);
        let quoted = format!("`{}`", target.replace('`', "``"));
        match slot {
            DbSlot::Use => {
                // the original statement is being skipped; write our own, line count is restored at its end
                self.out.extend_from_slice(format!("USE {quoted};").as_bytes());
            }
            DbSlot::Create => self.put(quoted.as_bytes(), true),
            DbSlot::None => {}
        }
        Ok(())
    }

    // ---- DEFINER

    fn def_has_value(&self) -> bool {
        self.def.as_ref().is_some_and(|d| d.iter().any(|c| !is_ws(*c) && *c != b'='))
    }

    fn def_end(&mut self) -> R {
        let Some(raw) = self.def.take() else { return Ok(()) };
        let word = std::mem::take(&mut self.def_word);
        let parsed = parse_definer(&raw);
        let mut original = word;
        original.extend_from_slice(&raw);
        match (parsed, self.cfg.definer.clone()) {
            (Some((u, h)), policy) => {
                self.rep.definers.insert(format!("{u}@{h}"));
                let replacement: Option<(String, String)> = match policy {
                    DefinerPolicy::Keep => None,
                    DefinerPolicy::Strip => {
                        self.rep.definers_rewritten += 1;
                        return Ok(());
                    }
                    DefinerPolicy::Replace { user, host } => Some((user, host)),
                    DefinerPolicy::KeepKnown { known, fallback } => (!known.contains(&(u.clone(), h.clone()))).then_some(fallback),
                };
                match replacement {
                    Some((ru, rh)) => {
                        self.rep.definers_rewritten += 1;
                        let text = format!("DEFINER=`{}`@`{}`", ru.replace('`', "``"), rh.replace('`', "``"));
                        // keep whitespace that followed the clause
                        let trail: Vec<u8> = raw.iter().rev().take_while(|c| is_ws(**c)).cloned().collect::<Vec<_>>().into_iter().rev().collect();
                        let mut t = text.into_bytes();
                        t.extend_from_slice(&trail);
                        self.put(&t, true);
                    }
                    None => self.put(&original, true),
                }
            }
            (None, _) => self.put(&original, true),
        }
        Ok(())
    }

    // ---- callbacks from the lexer

    fn word(&mut self, w: &[u8], next: u8) -> R {
        if let Some(d) = self.def.as_mut() {
            d.extend_from_slice(w);
            return Ok(());
        }
        if let Some(d) = self.delim_new.as_mut() {
            d.extend_from_slice(w);
            self.put(w, true);
            return Ok(());
        }
        let lc = lower(w);
        if self.slot != DbSlot::None {
            if self.slot == DbSlot::Create && matches!(lc.as_str(), "if" | "not" | "exists") {
                self.put(w, true);
                return Ok(());
            }
            let raw = w.to_vec();
            return self.capture_db(w, &raw);
        }
        if self.undecided && self.words.len() < 2 {
            self.words.push(lc.clone());
            self.on_head()?;
            if self.slot != DbSlot::None && lc == "database" {
                self.put(w, true);
                return Ok(());
            }
        }
        if self.skipping {
            return Ok(());
        }
        match lc.as_str() {
            "outfile" | "dumpfile" | "load_file" => self.violate(format!("the file writes or reads server files ({})", lc.to_uppercase()))?,
            "soname" => self.violate("the file loads a shared library (SONAME)".into())?,
            "mysql" if next == b'.' => self.violate("the file writes to or reads the 'mysql' system schema".into())?,
            "definer" if !matches!(self.cfg.definer, DefinerPolicy::Keep) || self.cfg.collect_violations => {
                self.def = Some(Vec::new());
                self.def_word = w.to_vec();
                return Ok(());
            }
            _ => {}
        }
        if let Some((_, msg)) = WARN_WORDS.iter().find(|(k, _)| *k == lc) {
            *self.rep.warnings.entry((*msg).to_string()).or_insert(0) += 1;
        }
        if self.cfg.fix_collations {
            if let Some(m) = map_collation(&lc) {
                *self.rep.collations.entry(lc.clone()).or_insert(0) += 1;
                self.put(m.as_bytes(), true);
                return Ok(());
            }
        }
        self.put(w, true);
        Ok(())
    }

    fn ident(&mut self, name: &[u8], next_dot: bool) -> R {
        let mut raw = Vec::with_capacity(name.len() + 2);
        raw.push(b'`');
        raw.extend_from_slice(name);
        raw.push(b'`');
        if let Some(d) = self.def.as_mut() {
            d.extend_from_slice(&raw);
            return Ok(());
        }
        if self.delim_new.is_some() {
            self.put(&raw, true);
            return Ok(());
        }
        if self.slot != DbSlot::None {
            let un = String::from_utf8_lossy(name).replace("``", "`");
            return self.capture_db(un.as_bytes(), &raw);
        }
        if self.skipping {
            return Ok(());
        }
        if next_dot {
            let n = String::from_utf8_lossy(name).replace("``", "`");
            if n.eq_ignore_ascii_case("mysql") {
                self.violate("the file writes to or reads the 'mysql' system schema".into())?;
            }
            if let Some(t) = self.cfg.rename.get(&n).cloned() {
                self.rep.databases.insert(n);
                let q = format!("`{}`", t.replace('`', "``"));
                self.put(q.as_bytes(), true);
                return Ok(());
            }
        }
        self.put(&raw, true);
        Ok(())
    }

    fn string(&mut self, b: &[u8]) -> R {
        if let Some(d) = self.def.as_mut() {
            d.extend_from_slice(b);
            if d.len() > 512 {
                return self.def_end();
            }
            return Ok(());
        }
        if self.slot != DbSlot::None && b.len() > 2 && (b[0] == b'\'' || b[0] == b'"') {
            let inner = &b[1..b.len() - 1];
            return self.capture_db(inner, b);
        }
        self.put(b, true);
        Ok(())
    }

    fn comment(&mut self, b: &[u8]) -> R {
        if self.def.is_some() {
            self.def_end()?;
        }
        self.put(b, false);
        Ok(())
    }

    fn dropped(&mut self, b: &[u8]) {
        // keep line numbers intact
        let n = count_nl(b);
        if n > 0 {
            self.put(&vec![b'\n'; n], false);
        }
    }

    fn drop_comment_open(&mut self, _raw: &[u8]) {
        self.rep.version_comments_removed += 1;
    }

    fn exec_open(&mut self, raw: &[u8]) -> R {
        if self.def.is_some() {
            self.def_end()?;
        }
        self.put(raw, true);
        Ok(())
    }

    fn exec_close(&mut self) -> R {
        if self.def.is_some() {
            self.def_end()?;
        }
        self.put(b"*/", false);
        Ok(())
    }

    fn flush_dpend(&mut self) {
        if !self.dpend.is_empty() {
            let p = std::mem::take(&mut self.dpend);
            self.put(&p, true);
        }
    }

    fn ws(&mut self, b: &[u8]) -> R {
        if self.def.is_some() && self.def_has_value() {
            self.def_end()?;
        }
        if let Some(d) = self.def.as_mut() {
            d.extend_from_slice(b);
            return Ok(());
        }
        self.flush_dpend();
        if self.delim_new.is_some() && b.contains(&b'\n') {
            // end of a DELIMITER line
            let d = self.delim_new.take().unwrap_or_default();
            if !d.is_empty() {
                self.delim = d;
            }
            self.put(b, false);
            self.new_stmt();
            return Ok(());
        }
        self.put(b, false);
        Ok(())
    }

    fn other(&mut self, b: u8) -> R {
        if self.def.is_some() {
            if matches!(b, b'=' | b'@' | b'(' | b')') {
                self.def.as_mut().unwrap().push(b);
                return Ok(());
            }
            self.def_end()?;
        }
        if let Some(d) = self.delim_new.as_mut() {
            d.push(b);
            self.put(&[b], true);
            return Ok(());
        }
        if b == b'\\' {
            self.violate("the file contains a backslash command outside a string (for example \\! runs a shell command)".into())?;
            self.put(&[b], true);
            return Ok(());
        }
        // statement terminator (possibly several bytes after DELIMITER)
        let d = self.delim.clone();
        if b == d[self.dpend.len()] {
            self.dpend.push(b);
            if self.dpend.len() == d.len() {
                self.dpend.clear();
                return self.end_statement();
            }
            return Ok(());
        }
        self.flush_dpend();
        if b == d[0] {
            self.dpend.push(b);
            if d.len() == 1 {
                self.dpend.clear();
                return self.end_statement();
            }
            return Ok(());
        }
        self.put(&[b], true);
        Ok(())
    }

    fn end_statement(&mut self) -> R {
        if self.def.is_some() {
            self.def_end()?;
        }
        if self.skipping {
            let n = self.skipped_nl;
            self.out.extend(std::iter::repeat_n(b'\n', n));
            self.new_stmt();
            return Ok(());
        }
        self.decide_keep();
        if self.has_content {
            let d = self.delim.clone();
            self.out.extend_from_slice(&d);
            self.rep.statements += 1;
            if self.cfg.commit_every_bytes > 0 && self.delim == b";" && matches!(self.words.first().map(String::as_str), Some("insert" | "replace")) {
                // `since_commit` is advanced as bytes are written; keep this on the same line
                if self.since_commit >= self.cfg.commit_every_bytes {
                    self.out.extend_from_slice(b"COMMIT;");
                    self.since_commit = 0;
                }
            }
        }
        self.new_stmt();
        Ok(())
    }

    fn finish(&mut self) -> R {
        if self.def.is_some() {
            self.def_end()?;
        }
        self.flush_dpend();
        if self.skipping {
            let n = self.skipped_nl;
            self.out.extend(std::iter::repeat_n(b'\n', n));
        }
        self.decide_keep();
        if self.cfg.commit_every_bytes > 0 {
            self.out.extend_from_slice(b"\nCOMMIT;\n");
        }
        Ok(())
    }
}

/// `= `user`@`host`` / `='user'@'host'` / `=user@host` / `=CURRENT_USER()` → (user, host)
fn parse_definer(raw: &[u8]) -> Option<(String, String)> {
    let s = String::from_utf8_lossy(raw).to_string();
    let s = s.trim().trim_start_matches('=').trim();
    if s.to_ascii_lowercase().starts_with("current_user") {
        return Some(("current_user".into(), "".into()));
    }
    fn token(s: &str) -> Option<(String, &str)> {
        let mut chars = s.char_indices();
        let (_, c) = chars.next()?;
        if c == '`' || c == '\'' || c == '"' {
            let mut out = String::new();
            let mut it = s[1..].chars().peekable();
            let mut consumed = 1;
            while let Some(ch) = it.next() {
                consumed += ch.len_utf8();
                if ch == c {
                    if it.peek() == Some(&c) {
                        it.next();
                        consumed += 1;
                        out.push(c);
                        continue;
                    }
                    return Some((out, &s[consumed..]));
                }
                out.push(ch);
            }
            None
        } else {
            let end = s.find('@').unwrap_or(s.len());
            Some((s[..end].to_string(), &s[end..]))
        }
    }
    let (user, rest) = token(s)?;
    let rest = rest.trim_start().strip_prefix('@')?.trim_start();
    let (host, _) = token(rest)?;
    Some((user, host))
}

// ============================================================ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cfg: Config, input: &str) -> (String, Report) {
        let mut s = Sanitizer::new(cfg);
        let mut out = Vec::new();
        s.feed(input.as_bytes(), &mut out).unwrap();
        s.finish(&mut out).unwrap();
        (String::from_utf8(out).unwrap(), s.report().clone())
    }

    fn strict() -> Config {
        Config { collect_violations: false, drop_account_statements: true, ..Config::scan() }
    }


    #[test]
    fn mariadb_sandbox_marker_is_a_plain_comment() {
        let (out, rep) = run(strict(), "/*M!999999\\- enable the sandbox mode */ \nCREATE TABLE t(a int);\n");
        assert!(out.contains("CREATE TABLE t"), "{out}");
        assert!(rep.violations.is_empty());
    }

    #[test]
    fn commits_are_batched_on_the_same_line() {
        let cfg = Config { commit_every_bytes: 50, ..strict() };
        let sql = "CREATE TABLE t(a int);\nINSERT INTO t VALUES (1),(2),(3),(4),(5),(6),(7),(8),(9),(10);\nINSERT INTO t VALUES (11);\nINSERT INTO t VALUES (12),(13),(14),(15),(16),(17),(18),(19),(20),(21),(22);\n";
        let (out, _) = run(cfg, sql);
        assert!(out.contains("(10);COMMIT;\n"), "{out}");
        assert!(out.ends_with("\nCOMMIT;\n"), "{out}");
        // the original lines stay where they were: only the closing COMMIT is added after them
        assert_eq!(out.matches('\n').count(), sql.matches('\n').count() + 2);
        assert!(!out.contains("INSERT INTO t VALUES (11);COMMIT"), "{out}");
    }

    fn run_err(cfg: Config, input: &str) -> String {
        let mut s = Sanitizer::new(cfg);
        let mut out = Vec::new();
        match s.feed(input.as_bytes(), &mut out).and_then(|_| s.finish(&mut out)) {
            Err(v) => v.0,
            Ok(()) => panic!("expected a violation, got: {}", String::from_utf8_lossy(&out)),
        }
    }

    const SAMPLE: &str = "-- MySQL dump 10.13  Distrib 8.0.36\n/*!40101 SET @OLD_CHARACTER_SET_CLIENT=@@CHARACTER_SET_CLIENT */;\n/*!80016 SET @x=1 */;\nDROP TABLE IF EXISTS `t`;\nCREATE TABLE `t` (\n  `id` int NOT NULL,\n  `name` varchar(20) COLLATE utf8mb4_0900_ai_ci DEFAULT NULL\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci /*!80016 DEFAULT ENCRYPTION='N' */;\nINSERT INTO `t` VALUES (1,'it''s utf8mb4_0900_ai_ci; \\' DEFINER=x; /*!80016 y */ \\n'),(2,\"a;b\");\n/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`localhost`*/ /*!50003 TRIGGER `trg` BEFORE INSERT ON `t` FOR EACH ROW SET NEW.id=1 */;;\nDELIMITER ;;\nCREATE DEFINER=`app`@`%` PROCEDURE `p`()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND ;;\nDELIMITER ;\nCOMMIT;\n";

    #[test]
    fn chunking_never_changes_the_output() {
        for cfg in [strict(), Config { definer: DefinerPolicy::Strip, ..strict() }] {
            let (whole, _) = run(cfg.clone(), SAMPLE);
            let mut s = Sanitizer::new(cfg);
            let mut out = Vec::new();
            for b in SAMPLE.as_bytes() {
                s.feed(std::slice::from_ref(b), &mut out).unwrap();
            }
            s.finish(&mut out).unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), whole);
        }
    }

    #[test]
    fn mysql8_dump_is_made_safe_for_mariadb() {
        let (out, rep) = run(strict(), SAMPLE);
        // outside row data nothing MySQL-8-specific is left
        let ddl: String = out.lines().filter(|l| !l.starts_with("INSERT")).collect::<Vec<_>>().join("\n");
        assert!(!ddl.contains("0900") && !ddl.contains("80016"), "{ddl}");
        assert!(out.contains("utf8mb4_unicode_ci"));
        assert_eq!(rep.version_comments_removed, 2);
        // the statement that held only a dropped comment leaves no stray ';'
        assert!(!out.contains("\n;\n"));
        // row data is untouched, including keywords, quotes and escapes inside strings
        assert!(out.contains("'it''s utf8mb4_0900_ai_ci; \\' DEFINER=x; /*!80016 y */ \\n'"), "{out}");
        assert!(out.contains("\"a;b\""));
        // routine body keeps its inner semicolons
        assert!(out.contains("SELECT 1;\n  SELECT 2;\nEND ;;"), "{out}");
        assert_eq!(rep.collations.get("utf8mb4_0900_ai_ci"), Some(&2));
    }

    #[test]
    fn line_numbers_are_preserved() {
        let (out, _) = run(strict(), SAMPLE);
        assert_eq!(out.matches('\n').count(), SAMPLE.matches('\n').count());
        let (out, _) = run(strict(), "USE `a`;\nGRANT ALL ON *.* TO x\nWITH GRANT OPTION;\nSELECT 1;\n");
        assert_eq!(out.matches('\n').count(), 4);
        assert!(out.contains("SELECT 1;"));
        assert!(!out.contains("GRANT"));
    }

    #[test]
    fn definer_policies() {
        let sql = "CREATE DEFINER=`bob`@`10.0.0.%` VIEW v AS SELECT 1;\nCREATE /*!50017 DEFINER='sue'@'localhost'*/ TRIGGER t BEFORE INSERT ON x FOR EACH ROW SET @a=1;\n";
        let (out, rep) = run(Config { definer: DefinerPolicy::Strip, ..strict() }, sql);
        assert!(!out.to_lowercase().contains("definer"), "{out}");
        assert_eq!(rep.definers_rewritten, 2);
        assert!(rep.definers.contains("bob@10.0.0.%") && rep.definers.contains("sue@localhost"));
        let (out, _) = run(Config { definer: DefinerPolicy::Replace { user: "app".into(), host: "%".into() }, ..strict() }, sql);
        assert!(out.contains("DEFINER=`app`@`%` VIEW"), "{out}");
        let known: HashSet<_> = [("sue".to_string(), "localhost".to_string())].into();
        let (out, rep) = run(Config { definer: DefinerPolicy::KeepKnown { known, fallback: ("app".into(), "%".into()) }, ..strict() }, sql);
        assert!(out.contains("DEFINER=`app`@`%` VIEW") && out.contains("DEFINER='sue'@'localhost'"), "{out}");
        assert_eq!(rep.definers_rewritten, 1);
        let (out, _) = run(Config { definer: DefinerPolicy::Keep, ..strict() }, sql);
        assert!(out.contains("`bob`@`10.0.0.%`"));
    }

    #[test]
    fn single_database_mode_retargets_the_file() {
        let sql = "CREATE DATABASE /*!32312 IF NOT EXISTS*/ `shop` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\nUSE `shop`;\nCREATE VIEW v AS SELECT `shop`.`t`.`id` FROM `shop`.`t`;\nINSERT INTO t VALUES ('`shop`.');\n";
        let mut cfg = strict();
        cfg.rename.insert("shop".into(), "newshop".into());
        let (out, rep) = run(cfg, sql);
        assert!(!out.contains("CREATE DATABASE") && !out.contains("USE "), "{out}");
        assert!(out.contains("`newshop`.`t`.`id`") && out.contains("FROM `newshop`.`t`"), "{out}");
        assert!(out.contains("'`shop`.'"), "{out}");
        assert!(rep.databases.contains("shop"));
        assert_eq!(rep.dropped.get("use"), Some(&1));
    }

    #[test]
    fn multi_database_mode_renames_and_limits() {
        let mut cfg = Config { single_target: false, ..strict() };
        cfg.allowed_dbs.insert("a".into());
        cfg.rename.insert("a".into(), "a_new".into());
        let (out, _) = run(cfg.clone(), "CREATE DATABASE IF NOT EXISTS `a` DEFAULT CHARACTER SET utf8mb4;\nUSE `a`;\nCREATE TABLE t (id int);\n");
        assert!(out.contains("CREATE DATABASE IF NOT EXISTS `a_new` DEFAULT CHARACTER SET utf8mb4;"), "{out}");
        assert!(out.contains("USE `a_new`;"), "{out}");
        assert!(run_err(cfg.clone(), "USE `other`;").contains("not selected"));
        assert!(run_err(cfg, "USE `mysql`;").contains("system database"));
    }

    #[test]
    fn shell_and_client_commands_are_refused() {
        for bad in ["\\! rm -rf /\n", "system ls\n", "source /etc/passwd\n", "SELECT 1;\nsystem id;\n", "SELECT 1; \\. /tmp/x\n", "tee /tmp/out\n", "  SOURCE x.sql;\n"] {
            let m = run_err(strict(), bad);
            assert!(m.contains("client command") || m.contains("backslash"), "{bad:?} -> {m}");
        }
        // harmless when quoted or merely part of data
        let (out, _) = run(strict(), "INSERT INTO t VALUES ('system ls', 'source x', '\\! y');\nSELECT `system`, `source` FROM t;\n/* system */\n-- source x\n");
        assert!(out.contains("'system ls'"));
    }

    #[test]
    fn dangerous_statements() {
        for bad in ["LOAD DATA INFILE '/etc/passwd' INTO TABLE t;", "SELECT 1 INTO OUTFILE '/tmp/x';", "SELECT * INTO DUMPFILE '/tmp/x' FROM t;", "CREATE FUNCTION f RETURNS STRING SONAME 'x.so';", "INSERT INTO mysql.user VALUES (1);", "UPDATE `mysql`.`user` SET x=1;", "SHUTDOWN;", "KILL 3;", "INSTALL PLUGIN p SONAME 'x';", "CREATE SERVER s FOREIGN DATA WRAPPER mysql OPTIONS (HOST 'x');", "SELECT LOAD_FILE('/etc/passwd');"] {
            run_err(strict(), bad);
        }
        let (out, rep) = run(strict(), "GRANT ALL ON *.* TO 'x'@'%';\nCREATE USER y IDENTIFIED BY 'p';\nALTER USER y;\nDROP USER y;\nSET PASSWORD FOR y = 'z';\nFLUSH PRIVILEGES;\nSET GLOBAL max_connections=1;\nSET @@GLOBAL.GTID_PURGED='x';\nCHANGE MASTER TO MASTER_HOST='h';\nSTART SLAVE;\nSET SESSION sql_mode='';\nSTART TRANSACTION;\nSELECT 1;\n");
        // the dropped statements leave only blank lines behind, so the line count is unchanged
        let kept: Vec<&str> = out.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(kept, ["SET SESSION sql_mode='';", "START TRANSACTION;", "SELECT 1;"]);
        assert_eq!(out.matches('\n').count(), 13);
        assert!(rep.dropped.len() >= 5);
    }

    #[test]
    fn account_statements_can_be_kept_on_request() {
        let (out, _) = run(Config { drop_account_statements: false, ..strict() }, "GRANT SELECT ON a.* TO x;\n");
        assert!(out.contains("GRANT SELECT"));
    }

    #[test]
    fn scan_lists_definers_without_changing_them() {
        let (out, rep) = run(Config::scan(), "CREATE DEFINER=`bob`@`%` VIEW v AS SELECT 1;\n");
        assert!(out.contains("DEFINER=`bob`@`%`"), "{out}");
        assert!(rep.definers.contains("bob@%"));
        assert_eq!(rep.definers_rewritten, 0);
    }

    #[test]
    fn scan_mode_collects_everything() {
        let mut s = Sanitizer::new(Config::scan());
        let mut out = Vec::new();
        s.feed(b"system ls;\nLOAD DATA INFILE 'x' INTO TABLE t;\nSELECT 1 INTO OUTFILE '/x';\n", &mut out).unwrap();
        s.finish(&mut out).unwrap();
        assert!(s.report().violations.len() >= 3, "{:?}", s.report().violations);
    }

    #[test]
    fn warnings_and_unknown_flavours() {
        let (_, rep) = run(strict(), "CREATE TABLE g (p POINT SRID 4326) SECONDARY_ENGINE=x;\n");
        assert_eq!(rep.warnings.len(), 2);
        assert_eq!(map_collation("utf8mb4_0900_as_cs"), Some("utf8mb4_bin"));
        assert_eq!(map_collation("utf8mb4_0900_bin"), Some("utf8mb4_bin"));
        assert_eq!(map_collation("utf8mb4_ja_0900_as_cs"), Some("utf8mb4_bin"));
        assert_eq!(map_collation("utf8mb4_general_ci"), None);
        assert_eq!(map_collation("latin1_swedish_ci"), None);
    }

    #[test]
    fn binary_and_odd_input_does_not_panic() {
        let mut s = Sanitizer::new(strict());
        let mut out = Vec::new();
        let junk: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        let _ = s.feed(&junk, &mut out);
        let _ = s.finish(&mut out);
        let mut s = Sanitizer::new(Config::scan());
        let _ = s.feed(b"'unterminated \\", &mut out);
        let _ = s.feed(b"/*!80016 never closed", &mut out);
        let _ = s.finish(&mut out);
    }
}
