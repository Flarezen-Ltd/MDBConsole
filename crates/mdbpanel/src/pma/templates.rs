//! Generated files for the phpMyAdmin integration.

/// Web root served by nginx; phpMyAdmin lives in `<root>/pma`.
pub const WEB_ROOT: &str = "/usr/share/mdbpanel-pma";
pub const PMA_DIR: &str = "/usr/share/mdbpanel-pma/pma";
/// Outside the /pma/ URL space (nginx returns 404 for everything else).
pub const SECRET_FILE: &str = "/usr/share/mdbpanel-pma/signon-secret.php";
pub const TMP_DIR: &str = "/var/lib/mdbpanel/pma-tmp";
pub const NGINX_CONF: &str = "/etc/nginx/conf.d/mdbpanel-pma.conf";
pub const SIGNON_SCRIPT: &str = "mdbpanel-signon.php";
pub const SESSION_NAME: &str = "MdbPanelSignon";

pub fn nginx_conf(port: u16, fpm_socket: &str) -> String {
    format!(
        r#"# Managed by mdbpanel — phpMyAdmin, reachable only through the panel's proxy.
map $http_x_forwarded_proto $mdbpanel_pma_https {{
    https on;
    default off;
}}

# The panel proxy passes the browser's Host as X-Forwarded-Host.
map $http_x_forwarded_host $mdbpanel_pma_host {{
    "" $host;
    default $http_x_forwarded_host;
}}

server {{
    listen 127.0.0.1:{port};
    server_name _;
    root {WEB_ROOT};
    absolute_redirect off;
    server_tokens off;
    client_max_body_size 512m;

    location / {{
        return 404;
    }}

    location ^~ /pma/ {{
        index index.php;
        try_files $uri $uri/ =404;

        location ~ ^/pma/(libraries|templates|setup|vendor|sql|src|config|tmp|resources)/ {{
            deny all;
        }}

        location ~ \.php$ {{
            try_files $uri =404;
            fastcgi_pass unix:{fpm_socket};
            include fastcgi_params;
            fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
            fastcgi_param HTTPS $mdbpanel_pma_https;
            fastcgi_param HTTP_HOST $mdbpanel_pma_host;
            fastcgi_param PHP_VALUE "upload_max_filesize=512M
post_max_size=512M
memory_limit=512M
max_execution_time=600
session.gc_maxlifetime=28800
display_errors=Off
error_reporting=E_ALL & ~E_DEPRECATED";
            fastcgi_read_timeout 600;
            fastcgi_buffers 16 32k;
            fastcgi_buffer_size 64k;
        }}
    }}
}}
"#
    )
}

/// `tcp` connects over 127.0.0.1 instead of the Unix socket. Needed on SELinux systems
/// (AlmaLinux/RHEL), where php-fpm may not talk to MariaDB's socket.
pub fn config_inc(blowfish_hex: &str, socket: &str, tcp: bool) -> String {
    let conn = if tcp {
        "$cfg['Servers'][$i]['host'] = '127.0.0.1';\n$cfg['Servers'][$i]['connect_type'] = 'tcp';".to_string()
    } else {
        format!("$cfg['Servers'][$i]['host'] = 'localhost';\n$cfg['Servers'][$i]['socket'] = '{socket}';")
    };
    format!(
        r#"<?php
// Managed by mdbpanel. Regenerated on reinstall.
declare(strict_types=1);

$cfg['blowfish_secret'] = sodium_hex2bin('{blowfish_hex}');
$cfg['TempDir'] = '{TMP_DIR}';
$cfg['VersionCheck'] = false;
$cfg['SendErrorReports'] = 'never';
$cfg['CheckConfigurationPermissions'] = false;
$cfg['PmaNoRelation_DisableWarning'] = true;
$cfg['ShowPhpInfo'] = false;
$cfg['LoginCookieValidity'] = 28800;
$cfg['UploadDir'] = '';
$cfg['SaveDir'] = '';

$https = (($_SERVER['HTTPS'] ?? 'off') === 'on');

// 1: one-click sign-on from the panel
$i = 1;
$cfg['Servers'][$i]['verbose'] = 'MariaDB (panel sign-on)';
$cfg['Servers'][$i]['auth_type'] = 'signon';
$cfg['Servers'][$i]['SignonSession'] = '{SESSION_NAME}';
$cfg['Servers'][$i]['SignonCookieParams'] = ['lifetime' => 0, 'path' => '/pma/', 'domain' => '', 'secure' => $https, 'httponly' => true, 'samesite' => 'Strict'];
$cfg['Servers'][$i]['SignonURL'] = '/phpmyadmin?sso=1';
$cfg['Servers'][$i]['LogoutURL'] = '/phpmyadmin';
{conn}

// 2: log in with any database user's own credentials
$i++;
$cfg['Servers'][$i]['verbose'] = 'MariaDB (username & password)';
$cfg['Servers'][$i]['auth_type'] = 'cookie';
{conn}
$cfg['Servers'][$i]['AllowRoot'] = false;
"#
    )
}

pub fn secret_php(secret: &str) -> String {
    format!("<?php\nreturn '{secret}';\n")
}

/// Receives credentials as headers injected by the panel's proxy (only for
/// a valid one-time token) and hands them to phpMyAdmin's signon session.
pub fn signon_php(tcp: bool) -> String {
    let host = if tcp { "127.0.0.1" } else { "localhost" };
    format!(
        r#"<?php
// Managed by mdbpanel.
declare(strict_types=1);

$secret = require '{SECRET_FILE}';
$given = $_SERVER['HTTP_X_MDBPANEL_SECRET'] ?? '';
$user = $_SERVER['HTTP_X_MDBPANEL_USER'] ?? '';
$pass = $_SERVER['HTTP_X_MDBPANEL_PASS'] ?? '';

if ($secret === '' || !hash_equals($secret, $given) || $user === '' || $pass === '') {{
    header('Location: /phpmyadmin?sso=1', true, 302);
    exit;
}}

$https = (($_SERVER['HTTPS'] ?? 'off') === 'on');
session_name('{SESSION_NAME}');
session_set_cookie_params(['lifetime' => 0, 'path' => '/pma/', 'domain' => '', 'secure' => $https, 'httponly' => true, 'samesite' => 'Strict']);
session_start();
session_regenerate_id(true);
$_SESSION['PMA_single_signon_user'] = $user;
$_SESSION['PMA_single_signon_password'] = $pass;
$_SESSION['PMA_single_signon_host'] = '{host}';
session_write_close();

header('Cache-Control: no-store');
header('Location: index.php?server=1', true, 302);
"#
    )
}
