use std::ffi::c_void;
use std::os::windows::fs::OpenOptionsExt;

use serde_json::Value;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR};

/// Updates stay switched off until the release pipeline on the repository below has shipped a
/// verified installer: no automatic or manual check and no update buttons.
pub const ENABLED: bool = false;

const REPO: &str = "vdgmstd/Gearbar";
const INSTALLER: &str = "GearBar-Setup.exe";
const MANIFEST: &str = "SHA256.txt";
const MAX_BODY: usize = 64 * 1024 * 1024;

pub struct Release {
    pub version: String,
    installer: String,
    manifest: String,
}

fn version(value: &str) -> Option<[u32; 3]> {
    let pieces: Vec<_> = value.trim_start_matches(['v', 'V']).split('.').collect();
    if !(2..=3).contains(&pieces.len()) || pieces.iter().any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let mut result = [0; 3];
    for (index, piece) in pieces.into_iter().enumerate() {
        result[index] = piece.parse().ok()?;
    }
    Some(result)
}

fn parse_release(release: &Value) -> Option<Release> {
    if release["draft"].as_bool() != Some(false) || release["prerelease"].as_bool() != Some(false) {
        return None;
    }
    let tag = release["tag_name"].as_str()?;
    if version(tag)? <= version(env!("CARGO_PKG_VERSION"))? {
        return None;
    }
    let assets = release["assets"].as_array()?;
    let url = |name| {
        let expected = format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
        assets
            .iter()
            .any(|asset| asset["name"].as_str() == Some(name) && asset["browser_download_url"].as_str() == Some(&expected))
            .then_some(expected)
    };
    Some(Release { version: tag.to_owned(), installer: url(INSTALLER)?, manifest: url(MANIFEST)? })
}

pub fn check() -> Result<Option<Release>, String> {
    let answer = http_get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?;
    let release = serde_json::from_slice(&answer).map_err(|error| error.to_string())?;
    Ok(parse_release(&release))
}

fn is_sha256(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Accept classic `sha256sum` lines (`<hash>  <file>`) and the reversed
/// `filename  <hash>` layout some PowerShell release notes used.
fn checksum(manifest: &str) -> Option<String> {
    let mut matches = manifest.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let first = fields.next()?;
        let second = fields.next()?;
        if fields.next().is_some() {
            return None;
        }
        let hash = if is_sha256(first) && second.trim_start_matches('*') == INSTALLER {
            first
        } else if first.trim_start_matches('*') == INSTALLER && is_sha256(second) {
            second
        } else {
            return None;
        };
        Some(hash.to_ascii_lowercase())
    });
    let expected = matches.next()?;
    matches.next().is_none().then_some(expected)
}

fn hash(bytes: &[u8]) -> Result<String, String> {
    let mut digest = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) }.ok().map_err(|e| e.to_string())?;
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn install(release: &Release) -> Result<(), String> {
    let manifest = http_get(&release.manifest)?;
    let expected = checksum(std::str::from_utf8(&manifest).map_err(|error| error.to_string())?)
        .ok_or("A unique SHA-256 checksum for the installer is required.")?;
    let bytes = http_get(&release.installer)?;
    if hash(&bytes)? != expected {
        return Err("The installer checksum does not match.".into());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let folder = std::env::temp_dir().join(format!("GearBar-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let setup = folder.join(INSTALLER);
    std::fs::write(&setup, bytes).map_err(|e| e.to_string())?;
    let readonly = std::fs::OpenOptions::new().read(true).share_mode(1).open(&setup).map_err(|e| e.to_string())?;
    let data = std::fs::read(&setup).map_err(|e| e.to_string())?;
    if hash(&data)? != expected {
        return Err("The saved installer failed verification.".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut process = std::process::Command::new(&setup);
    process.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/AUTORESTART=1"]);
    if let Some(directory) = exe.parent() {
        process.arg(format!("/DIR={}", directory.display()));
    }
    process.spawn().map_err(|e| e.to_string())?;
    drop(readonly);
    Ok(())
}

// WinHTTP transport.
struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Hosts a download may be redirected to (GitHub's API, pages and release file servers).
pub fn trusted_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    h == "github.com" || h == "api.github.com" || h.ends_with(".githubusercontent.com") || h == "githubusercontent.com"
}

/// HTTPS GET. Redirects are followed by WinHTTP but never to plain HTTP, and the final address
/// must be on one of GitHub's hosts. Errors on non-200 answers and on bodies over MAX_BODY.
pub fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("only https URLs are used")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    if !trusted_host(host) {
        return Err(format!("{host} is not one of GitHub's hosts"));
    }
    unsafe {
        let session = Handle(WinHttpOpen(
            &HSTRING::from(format!("GearBar/{}", env!("CARGO_PKG_VERSION"))),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("WinHTTP is not available".into());
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        // Never follow a redirect from HTTPS to HTTP (also WinHTTP's default; set explicitly).
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        let _ = WinHttpSetOption(Some(session.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&policy.to_le_bytes()));
        let connect = Handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0));
        if connect.0.is_null() {
            return Err(format!("cannot reach {host}"));
        }
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            &HSTRING::from("GET"),
            &HSTRING::from(path.as_str()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err("cannot create the request".into());
        }
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        let _ = WinHttpAddRequestHeaders(request.0, &headers, WINHTTP_ADDREQ_FLAG_ADD);
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| format!("no connection ({})", e.message()))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| format!("no answer ({})", e.message()))?;
        // Where the redirects ended.
        let mut buf = vec![0u16; 2048];
        let mut len = (buf.len() * 2) as u32;
        WinHttpQueryOption(request.0, WINHTTP_OPTION_URL, Some(buf.as_mut_ptr().cast()), &mut len).map_err(|e| e.to_string())?;
        {
            let final_url = String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]);
            let final_url = final_url.trim_end_matches('\0');
            let ok = final_url.strip_prefix("https://").and_then(|r| r.split(['/', ':']).next()).is_some_and(trusted_host);
            if !ok {
                return Err(format!("the download was redirected to an unexpected address ({final_url})"));
            }
        }
        let mut status = 0u32;
        let mut len = 4u32;
        let mut index = 0u32;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            &mut index,
        );
        if status != 200 {
            return Err(if status == 404 { "no release found".into() } else { format!("HTTP {status}") });
        }
        let mut body = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read).map_err(|e| e.message().to_string())?;
            if read == 0 {
                break;
            }
            if body.len() + read as usize > MAX_BODY {
                return Err("the download is far larger than expected - stopped".into());
            }
            body.extend_from_slice(&buf[..read as usize]);
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETUP_HASH: &str = "663d0fde6d95a8a36acce40d8f31e780909686c55e5a6cd3938fdc4d97d9df08";

    #[test]
    fn checksum_accepts_sha256sum_order() {
        let manifest = format!("{SETUP_HASH}  {INSTALLER}\nother  GearBar.exe\n");
        assert_eq!(checksum(&manifest).as_deref(), Some(SETUP_HASH));
    }

    #[test]
    fn checksum_accepts_filename_first_order() {
        let manifest = format!(
            "{INSTALLER}  {}\nGearBar.exe        35a0f68c3ed525104c264cdf1400517a54b2e94599b3db8814cf555c57103ba0\n",
            SETUP_HASH.to_ascii_uppercase()
        );
        assert_eq!(checksum(&manifest).as_deref(), Some(SETUP_HASH));
    }

    #[test]
    fn checksum_rejects_missing_or_duplicate_installer_lines() {
        assert!(checksum("deadbeef  other.exe\n").is_none());
        let dup = format!("{SETUP_HASH}  {INSTALLER}\n{SETUP_HASH}  {INSTALLER}\n");
        assert!(checksum(&dup).is_none());
    }
}
