import { Fragment } from "react";
import { cn } from "@/lib/utils";

/** Inline: **bold**, `code` and [text](https://link). Nothing else, and never raw HTML. */
function Inline({ text }: { text: string }) {
  const parts = text.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\(https?:\/\/[^)\s]+\))/g);
  return (
    <>
      {parts.map((p, i) => {
        if (p.startsWith("**") && p.endsWith("**")) return <strong key={i} className="font-semibold text-foreground">{p.slice(2, -2)}</strong>;
        if (p.startsWith("`") && p.endsWith("`")) return <code key={i} className="rounded bg-muted px-1 py-0.5 font-mono text-[0.85em]">{p.slice(1, -1)}</code>;
        const m = p.match(/^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/);
        if (m)
          return (
            <a key={i} href={m[2]} target="_blank" rel="noreferrer noopener" className="text-primary underline underline-offset-2">
              {m[1]}
            </a>
          );
        return <Fragment key={i}>{p}</Fragment>;
      })}
    </>
  );
}

/** Small, safe renderer for release notes: headings, bullet lists, paragraphs and fenced code. */
export function Markdown({ source, className }: { source: string; className?: string }) {
  const lines = source.replace(/\r\n/g, "\n").split("\n");
  const blocks: React.ReactNode[] = [];
  let list: string[] = [];
  let code: string[] | null = null;
  const flush = () => {
    if (list.length) {
      blocks.push(
        <ul key={blocks.length} className="my-1.5 list-disc space-y-1 pl-5">
          {list.map((l, i) => (
            <li key={i}>
              <Inline text={l} />
            </li>
          ))}
        </ul>,
      );
      list = [];
    }
  };
  for (const raw of lines) {
    if (raw.trim().startsWith("```")) {
      if (code) {
        blocks.push(
          <pre key={blocks.length} className="my-2 overflow-x-auto rounded-md border bg-muted/50 p-2.5 font-mono text-xs">
            {code.join("\n")}
          </pre>,
        );
        code = null;
      } else {
        flush();
        code = [];
      }
      continue;
    }
    if (code) {
      code.push(raw);
      continue;
    }
    const line = raw.trimEnd();
    const h = line.match(/^(#{1,4})\s+(.*)$/);
    const li = line.match(/^\s*[-*]\s+(.*)$/);
    if (li) {
      list.push(li[1]);
      continue;
    }
    flush();
    if (h) {
      blocks.push(
        <h4 key={blocks.length} className="mt-3 mb-1 text-[11px] font-semibold tracking-wide text-muted-foreground uppercase first:mt-0">
          {h[2]}
        </h4>,
      );
    } else if (line.trim() === "---") {
      // The release footer (install instructions) is for the GitHub page, not the in-app view.
      break;
    } else if (line.trim()) {
      blocks.push(
        <p key={blocks.length} className="my-1.5">
          <Inline text={line} />
        </p>,
      );
    }
  }
  flush();
  return <div className={cn("text-[13px] leading-relaxed text-muted-foreground", className)}>{blocks}</div>;
}
