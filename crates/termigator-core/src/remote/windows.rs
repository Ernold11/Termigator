//! Files panel commands for a Windows OpenSSH host: the same results as the `sh` commands in
//! [`super::listing`], from a PowerShell script sent as `powershell -EncodedCommand` (one
//! argument with no quoting of its own, so cmd.exe and PowerShell as the SSH shell both run it).
//!
//! Paths are kept in the SFTP form the terminal's folder reports use, `/C:/Users/me` (`/` lists
//! the drives), so `remote_join` / `remote_parent` and `scp` work on them unchanged. Windows
//! has no POSIX modes: folders show as `drwxr-xr-x`, files as `-rw-r--r--` (`-r--r--r--` when
//! read-only), links (symbolic links, junctions) as `l` with their target.

use base64::Engine as _;

use super::listing::LS_MARKER;

/// A Windows host's folder report (`/C:\Users\me`, cmd's OSC 7) or panel path (`/C:/Users/me`).
pub fn is_windows_path(path: &[u8]) -> bool {
    matches!(path, [b'/', d, b':', rest @ ..]
        if d.is_ascii_alphabetic() && matches!(rest.first(), None | Some(b'/' | b'\\')))
}

/// `/C:\Users\me` (cmd's folder report) in the panel's form, `/C:/Users/me`.
pub fn panel_path(path: &[u8]) -> Vec<u8> {
    let p: Vec<u8> = path
        .iter()
        .map(|&b| if b == b'\\' { b'/' } else { b })
        .collect();
    match p.iter().rposition(|&b| b != b'/') {
        Some(i) if i + 1 < p.len() && i > 0 => p[..=i].to_vec(),
        _ => p,
    }
}

/// The PowerShell helpers every script starts with: UTF-8 output without a BOM, stop on any
/// error (message on stderr, exit 1), and `Native`, a panel path as a Windows path.
const PRELUDE: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
trap { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }
function Native([string]$p) {
  if ($p -eq '' -or $p -eq '.') { return $HOME }
  $p = $p -replace '^/(?=[A-Za-z]:)', ''
  if ($p -match '^[A-Za-z]:$') { $p += '/' }
  return $p
}
function Out([string]$s) { [Console]::Out.Write($s) }
"#;

/// A PowerShell single-quoted string (every quote doubled; the bytes as UTF-8, lossy). The
/// typographic quotes end such a string too.
fn ps_string(b: &[u8]) -> String {
    let mut out = String::from("'");
    for c in String::from_utf8_lossy(b).chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// The remote command running `body` after [`PRELUDE`].
fn encoded(body: &str) -> Vec<u8> {
    let script = format!("{PRELUDE}{body}");
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let b64 = base64::engine::general_purpose::STANDARD.encode(utf16);
    format!("powershell -NoProfile -NonInteractive -EncodedCommand {b64}").into_bytes()
}

/// [`super::listing::RemoteOps::list_dir_argv`]'s output (`F` records) for `path`.
pub fn list_dir(path: &[u8]) -> Vec<u8> {
    encoded(&format!(
        r#"$p = {path}
Out "{LS_MARKER}`n"
if ($p -eq '/') {{
  Out "/`nF`n"
  foreach ($d in Get-PSDrive -PSProvider FileSystem) {{ Out ("drwxr-xr-x`0" + "0`0`0`0" + $d.Name + ":`0`0") }}
  exit 0
}}
$dir = Get-Item -LiteralPath (Native $p) -Force
Out ('/' + ($dir.FullName -replace '\\', '/').TrimEnd('/') + "`nF`n")
foreach ($e in Get-ChildItem -LiteralPath $dir.FullName -Force) {{
  $link = [bool]($e.Attributes -band [IO.FileAttributes]::ReparsePoint) -and $e.LinkType
  $target = if ($link) {{ ($e.Target | Select-Object -First 1) -replace '\\', '/' }} else {{ '' }}
  if ($link) {{ $mode = 'lrwxrwxrwx' }}
  elseif ($e.PSIsContainer) {{ $mode = 'drwxr-xr-x' }}
  elseif ($e.IsReadOnly) {{ $mode = '-r--r--r--' }}
  else {{ $mode = '-rw-r--r--' }}
  $size = if ($e.PSIsContainer) {{ 0 }} else {{ $e.Length }}
  Out ($mode + "`0" + $size + "`0" + $e.LastWriteTime.ToString('yyyy-MM-dd HH:mm') + "`0`0" + $e.Name + "`0" + $target + "`0")
}}
"#,
        path = ps_string(path),
    ))
}

/// [`super::upload_links::list_argv`] for the folder `path`.
pub fn list_links(path: &[u8]) -> Vec<u8> {
    use super::upload_links::{END, START};
    encoded(&format!(
        r#"Out "{START}`0"
$root = Native {path}
if (Test-Path -LiteralPath $root -PathType Container) {{
  $root = (Get-Item -LiteralPath $root -Force).FullName.TrimEnd('\')
  function Found([string]$p) {{ Out ('.' + $p.Substring($root.Length).Replace('\', '/') + "`0") }}
  $todo = New-Object System.Collections.Generic.Stack[string]
  $todo.Push($root)
  while ($todo.Count) {{
    $d = $todo.Pop()
    try {{ $items = @(Get-ChildItem -LiteralPath $d -Force) }} catch {{ Found $d; continue }}
    foreach ($e in $items) {{
      if (($e.Attributes -band [IO.FileAttributes]::ReparsePoint) -and $e.LinkType) {{ Found $e.FullName }}
      elseif ($e.PSIsContainer) {{ $todo.Push($e.FullName) }}
    }}
  }}
}}
Out "{END}`0"
"#,
        path = ps_string(path),
    ))
}

/// `<size> <mtime seconds>` ([`super::listing::RemoteOps::stat_argv`]).
pub fn stat(path: &[u8]) -> Vec<u8> {
    encoded(&format!(
        "$i = Get-Item -LiteralPath (Native {}) -Force\n\
         Out (\"$($i.Length) \" + [DateTimeOffset]::new($i.LastWriteTimeUtc).ToUnixTimeSeconds())\n",
        ps_string(path)
    ))
}

/// `mkdir -p`.
pub fn mkdir(path: &[u8]) -> Vec<u8> {
    encoded(&format!(
        "New-Item -ItemType Directory -Force -Path (Native {}) | Out-Null\n",
        ps_string(path)
    ))
}

/// A rename that never clobbers (exit 17 with the same message as the `sh` one).
pub fn rename(old: &[u8], new: &[u8]) -> Vec<u8> {
    let base = new.rsplit(|b| *b == b'/').next().unwrap_or(new);
    encoded(&format!(
        "$n = Native {n}\n\
         if (Test-Path -LiteralPath $n) {{ [Console]::Error.WriteLine({msg}); exit 17 }}\n\
         Move-Item -LiteralPath (Native {o}) -Destination $n\n",
        n = ps_string(new),
        o = ps_string(old),
        msg = ps_string(&[b"'".as_slice(), base, b"' already exists"].concat()),
    ))
}

/// `rm -rf` of every path (the caller has refused the placeholders).
pub fn delete_many<P: AsRef<[u8]>>(paths: &[P]) -> Vec<u8> {
    let list: Vec<String> = paths
        .iter()
        .map(|p| format!("(Native {})", ps_string(p.as_ref())))
        .collect();
    encoded(&format!(
        "foreach ($p in @({})) {{ Remove-Item -LiteralPath $p -Recurse -Force }}\n",
        list.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(cmd: &[u8]) -> String {
        let text = String::from_utf8(cmd.to_vec()).unwrap();
        let b64 = text.rsplit(' ').next().unwrap();
        let utf16 = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let units: Vec<u16> = utf16
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    /// PowerShell ends a single-quoted string at the typographic quotes too.
    #[test]
    fn every_quote_character_of_powershell_is_doubled() {
        for q in ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
            let got = ps_string(format!("x{q};y").as_bytes());
            assert_eq!(got, format!("'x{q}{q};y'"));
        }
    }

    #[test]
    fn windows_paths_from_reports_and_the_panel() {
        assert!(is_windows_path(b"/C:\\Users\\me"));
        assert!(is_windows_path(b"/c:/Users"));
        assert!(is_windows_path(b"/D:"));
        assert!(!is_windows_path(b"/home/me"));
        assert!(!is_windows_path(b"/C:x"));
        assert!(!is_windows_path(b"C:/Users"));
        assert_eq!(panel_path(b"/C:\\Users\\me"), b"/C:/Users/me");
        assert_eq!(panel_path(b"/C:\\"), b"/C:");
        assert_eq!(panel_path(b"/"), b"/");
    }

    #[test]
    fn scripts_quote_paths_as_powershell_strings() {
        let cmd = list_dir(b"/C:/Users/it's me");
        assert!(cmd.starts_with(b"powershell -NoProfile -NonInteractive -EncodedCommand "));
        let s = script(&cmd);
        assert!(s.contains("$p = '/C:/Users/it''s me'"), "{s}");
        assert!(s.contains(LS_MARKER));
        let s = script(&delete_many(&[b"/C:/a".as_slice(), b"/C:/b c"]));
        assert!(s.contains("@((Native '/C:/a'), (Native '/C:/b c'))"), "{s}");
        let s = script(&rename(b"/C:/a", b"/C:/b"));
        assert!(
            s.contains("exit 17") && s.contains("'''b'' already exists'"),
            "{s}"
        );
    }
}
