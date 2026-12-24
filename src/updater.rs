//! Updates from the releases of the repository below: the newest release's file for this copy (the
//! installer, or the bare program where GearBar runs without one), checked against the SHA-256 list
//! of the same release. Nothing but the request itself is sent.
//!
//! The newest release is where GitHub's "latest release" page leads (`…/releases/tag/<tag>`), not
//! GitHub's API: the API answers 60 calls an hour per address, shared by everyone behind it (a
//! provider's or an office's address), and a check that found it used up waited for hours.
use std::ffi::c_void;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR};

const REPO: &str = "vdgmstd/Gearbar";
/// Where a person finds the releases.
pub const PAGE: &str = "https://github.com/vdgmstd/Gearbar/releases/latest";
const INSTALLER: &str = "GearBar-Setup.exe";
const PROGRAM: &str = "GearBar.exe";
const MANIFEST: &str = "SHA256.txt";
const MAX_BODY: usize = 64 * 1024 * 1024;

pub struct Release {
    /// The release's tag, e.g. "v1.7.6".
    pub version: String,
    /// `INSTALLER` or `PROGRAM`.
    file: &'static str,
    download: String,
    /// The file's SHA-256 from the release's list.
    checksum: String,
}

impl Release {
    /// The version for people: "1.7.6".
    pub fn number(&self) -> &str {
        self.version.trim_start_matches(['v', 'V'])
    }
}

/// Where an update stands, for its progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Bytes so far and in all (when the server tells).
    Download(u64, Option<u64>),
    Verify,
    Install,
}

/// What this copy is updated with: the installer where it was used (its uninstaller lies next to
/// the program), else the program itself, wherever it is kept.
fn file_for(exe: &Path) -> &'static str {
    if exe.with_file_name("unins000.exe").exists() { INSTALLER } else { PROGRAM }
}

pub fn version(value: &str) -> Option<[u32; 3]> {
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

/// The tag the "latest release" page led to, from the address it ended at. GitHub shows drafts and
/// pre-releases nowhere there.
fn tag_of(landed: &str) -> Option<&str> {
    let prefix = format!("https://github.com/{REPO}/releases/tag/");
    let start = landed.get(..prefix.len()).filter(|head| head.eq_ignore_ascii_case(&prefix))?;
    let tag = &landed[start.len()..];
    (!tag.is_empty() && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')).then_some(tag)
}

/// The release `tag` when it is newer than `current` (pre-release tags such as "v1.8.0-beta" are not).
fn newer(tag: &str, current: &str) -> bool {
    matches!((version(tag), version(current)), (Some(new), Some(now)) if new > now)
}

fn asset(tag: &str, name: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/{tag}/{name}")
}

/// The newest release, when it is newer than this copy and its list holds a checksum for this
/// copy's file (a release whose files are still being uploaded is not offered yet).
pub fn check() -> Result<Option<Release>, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let file = file_for(&exe);
    let (landed, _) = fetch("HEAD", PAGE, None)?;
    let tag = tag_of(&landed).ok_or("no release found")?;
    if !newer(tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let (_, manifest) = fetch("GET", &asset(tag, MANIFEST), None)?;
    let checksum = checksum(std::str::from_utf8(&manifest).map_err(|error| error.to_string())?, file)
        .ok_or("The release has no single SHA-256 checksum for the download.")?;
    Ok(Some(Release { version: tag.to_owned(), file, download: asset(tag, file), checksum }))
}

fn is_sha256(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Accept classic `sha256sum` lines (`<hash>  <file>`) and the reversed
/// `filename  <hash>` layout some PowerShell release notes used.
fn checksum(manifest: &str, file: &str) -> Option<String> {
    let mut matches = manifest.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let first = fields.next()?;
        let second = fields.next()?;
        if fields.next().is_some() {
            return None;
        }
        let hash = if is_sha256(first) && second.trim_start_matches('*') == file {
            first
        } else if first.trim_start_matches('*') == file && is_sha256(second) {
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

/// Downloads the release's file and checks it against the release's list.
fn download(release: &Release, step: &dyn Fn(Step)) -> Result<(Vec<u8>, String), String> {
    let (_, bytes) = fetch("GET", &release.download, Some(&|done, total| step(Step::Download(done, total))))?;
    step(Step::Verify);
    if hash(&bytes)? != release.checksum {
        return Err("The checksum of the download does not match.".into());
    }
    Ok((bytes, release.checksum.clone()))
}

/// Installs the release. True: this process has to end now, its successor waits for that; the
/// installer ends it by itself. `before` runs once the download is there and good; `step` hears
/// how far it got.
pub fn install(release: &Release, before: impl FnOnce(), step: &dyn Fn(Step)) -> Result<bool, String> {
    let (bytes, expected) = download(release, step)?;
    before();
    step(Step::Install);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if release.file == PROGRAM {
        replace(&exe, &bytes, &expected)?;
        if let Err(error) = std::process::Command::new(&exe).arg("--updated").spawn() {
            restore(&exe);
            return Err(error.to_string());
        }
        return Ok(true);
    }
    run_installer(&exe, &bytes, &expected)?;
    Ok(false)
}

fn beside(exe: &Path, extra: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_owned();
    name.push(extra);
    exe.with_file_name(name)
}

/// Puts the new program in the place of the running one: Windows lets a running program be renamed,
/// not overwritten. The old one stays next to it until the next start (`clean_up`).
fn replace(exe: &Path, bytes: &[u8], expected: &str) -> Result<(), String> {
    let (new, old) = (beside(exe, ".new"), beside(exe, ".old"));
    let staged = std::fs::write(&new, bytes)
        .and_then(|()| std::fs::read(&new))
        .map_err(|e| e.to_string())
        .and_then(|saved| if hash(&saved)? == expected { Ok(()) } else { Err("The saved program failed verification.".into()) })
        .and_then(|()| if old.exists() { std::fs::remove_file(&old).map_err(|e| e.to_string()) } else { Ok(()) })
        .and_then(|()| std::fs::rename(exe, &old).map_err(|e| e.to_string()));
    if let Err(error) = staged {
        let _ = std::fs::remove_file(&new);
        return Err(error);
    }
    std::fs::rename(&new, exe).map_err(|error| {
        restore(exe);
        let _ = std::fs::remove_file(&new);
        error.to_string()
    })
}

/// The old program back in its place.
fn restore(exe: &Path) {
    let old = beside(exe, ".old");
    if old.exists() {
        let _ = std::fs::remove_file(exe);
        let _ = std::fs::rename(&old, exe);
    }
}

fn run_installer(exe: &Path, bytes: &[u8], expected: &str) -> Result<(), String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let folder = std::env::temp_dir().join(format!("{FOLDER}{}-{stamp}", std::process::id()));
    std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let setup = folder.join(INSTALLER);
    std::fs::write(&setup, bytes).map_err(|e| e.to_string())?;
    // Nobody can change the file between the check and its start.
    let readonly = std::fs::OpenOptions::new().read(true).share_mode(1).open(&setup).map_err(|e| e.to_string())?;
    let data = std::fs::read(&setup).map_err(|e| e.to_string())?;
    if hash(&data)? != expected {
        return Err("The saved installer failed verification.".into());
    }
    let mut process = std::process::Command::new(&setup);
    process.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/AUTORESTART=1"]);
    if let Some(directory) = exe.parent() {
        process.arg(format!("/DIR={}", directory.display()));
    }
    process.spawn().map_err(|e| e.to_string())?;
    drop(readonly);
    Ok(())
}

/// The start of the names of the installer's temporary folders.
const FOLDER: &str = "GearBar-";

/// Whether `name` is one of the installer's temporary folders: `FOLDER`, two numbers.
fn is_setup_folder(name: &str) -> bool {
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix(FOLDER).and_then(|rest| rest.split_once('-')).is_some_and(|(pid, stamp)| number(pid) && number(stamp))
}

/// Removes what an update left behind; run a while after the start, when the installer has ended.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(beside(&exe, ".old"));
    }
    for entry in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(is_setup_folder) {
            // Only what `run_installer` put there; a folder holding anything else stays.
            let _ = std::fs::remove_file(entry.path().join(INSTALLER));
            let _ = std::fs::remove_dir(entry.path());
        }
    }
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

/// Hosts a download may be redirected to (GitHub's pages and release file servers).
pub fn trusted_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    h == "github.com" || h.ends_with(".githubusercontent.com") || h == "githubusercontent.com"
}

/// An HTTPS request (`GET`, or `HEAD` for where it leads only): the address it ended at and the
/// body. Redirects are followed by WinHTTP but never to plain HTTP, and the final address must be on
/// one of GitHub's hosts. Errors on non-200 answers and on bodies over MAX_BODY. `progress` hears
/// the bytes read so far and the length the server announced.
fn fetch(method: &str, url: &str, progress: Option<&dyn Fn(u64, Option<u64>)>) -> Result<(String, Vec<u8>), String> {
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
            &HSTRING::from(method),
            &HSTRING::from(path.as_str()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err("cannot create the request".into());
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| format!("no connection ({})", e.message()))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| format!("no answer ({})", e.message()))?;
        // Where the redirects ended.
        let mut buf = vec![0u16; 2048];
        let mut len = (buf.len() * 2) as u32;
        WinHttpQueryOption(request.0, WINHTTP_OPTION_URL, Some(buf.as_mut_ptr().cast()), &mut len).map_err(|e| e.to_string())?;
        let landed = String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]).trim_end_matches('\0').to_owned();
        let ok = landed.strip_prefix("https://").and_then(|r| r.split(['/', ':']).next()).is_some_and(trusted_host);
        if !ok {
            return Err(format!("the download was redirected to an unexpected address ({landed})"));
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
        if method == "HEAD" {
            return Ok((landed, Vec::new()));
        }
        let mut total = 0u32;
        let (mut len, mut index) = (4u32, 0u32);
        let announced = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut total as *mut u32 as *mut c_void),
            &mut len,
            &mut index,
        )
        .is_ok()
        .then_some(u64::from(total));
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
            if let Some(progress) = progress {
                progress(body.len() as u64, announced);
            }
        }
        Ok((landed, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETUP_HASH: &str = "663d0fde6d95a8a36acce40d8f31e780909686c55e5a6cd3938fdc4d97d9df08";

    #[test]
    fn checksum_accepts_sha256sum_order() {
        let manifest = format!("{SETUP_HASH}  {INSTALLER}\nother  GearBar.exe\n");
        assert_eq!(checksum(&manifest, INSTALLER).as_deref(), Some(SETUP_HASH));
    }

    #[test]
    fn checksum_accepts_filename_first_order() {
        let manifest = format!(
            "{INSTALLER}  {}\nGearBar.exe        35a0f68c3ed525104c264cdf1400517a54b2e94599b3db8814cf555c57103ba0\n",
            SETUP_HASH.to_ascii_uppercase()
        );
        assert_eq!(checksum(&manifest, INSTALLER).as_deref(), Some(SETUP_HASH));
    }

    #[test]
    fn checksum_rejects_missing_or_duplicate_installer_lines() {
        assert!(checksum("deadbeef  other.exe\n", INSTALLER).is_none());
        let dup = format!("{SETUP_HASH}  {INSTALLER}\n{SETUP_HASH}  {INSTALLER}\n");
        assert!(checksum(&dup, INSTALLER).is_none());
    }

    #[test]
    fn the_tag_comes_from_where_the_latest_page_leads() {
        assert_eq!(tag_of("https://github.com/vdgmstd/Gearbar/releases/tag/v1.7.6"), Some("v1.7.6"));
        assert_eq!(tag_of("https://github.com/VDGMSTD/gearbar/releases/tag/v1.7.6"), Some("v1.7.6"));
        // No release yet: the page leads to the list of releases.
        assert_eq!(tag_of("https://github.com/vdgmstd/Gearbar/releases"), None);
        for odd in [
            "https://github.com/vdgmstd/Gearbar/releases/tag/",
            "https://github.com/vdgmstd/Gearbar/releases/tag/v1.7.6/extra",
            "https://github.com/vdgmstd/Gearbar/releases/tag/v1.7.6?x=1",
            "https://github.com/other/Gearbar/releases/tag/v1.7.6",
        ] {
            assert_eq!(tag_of(odd), None, "{odd}");
        }
    }

    #[test]
    fn only_newer_releases_are_offered() {
        assert!(newer("v1.5.0", "1.4.7"));
        assert!(newer("v1.10.0", "1.9.9"));
        for tag in ["v1.4.7", "v1.4.6", "v1.5.0-beta", "latest"] {
            assert!(!newer(tag, "1.4.7"), "{tag}");
        }
        assert_eq!(asset("v1.7.6", PROGRAM), "https://github.com/vdgmstd/Gearbar/releases/download/v1.7.6/GearBar.exe");
        let release = Release { version: "v1.7.6".into(), file: PROGRAM, download: String::new(), checksum: String::new() };
        assert_eq!(release.number(), "1.7.6");
    }

    #[test]
    fn the_program_is_replaced_in_place() {
        let folder = std::env::temp_dir().join(format!("gearbar-replace-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let exe = folder.join("My GearBar.exe");
        std::fs::write(&exe, b"old").unwrap();
        assert_eq!(file_for(&exe), PROGRAM);
        // A bad download changes nothing.
        assert!(replace(&exe, b"new", SETUP_HASH).is_err());
        assert_eq!((std::fs::read(&exe).unwrap(), std::fs::read_dir(&folder).unwrap().count()), (b"old".to_vec(), 1));
        replace(&exe, b"new", &hash(b"new").unwrap()).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        restore(&exe);
        assert_eq!((std::fs::read(&exe).unwrap(), std::fs::read_dir(&folder).unwrap().count()), (b"old".to_vec(), 1));
        std::fs::write(folder.join("unins000.exe"), b"").unwrap();
        assert_eq!(file_for(&exe), INSTALLER);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_own_folders_are_cleaned_up() {
        assert!(is_setup_folder("GearBar-1234-1766570000000000000"));
        for name in ["GearBar-Setup", "GearBar-1234", "GearBar-1234-", "GearBar-12-a", "gearbar-12-34x", "Other-12-34"] {
            assert!(!is_setup_folder(name), "{name}");
        }
    }

    /// Finds the published release as `check` does, then downloads and checks both of its files
    /// with their progress; installs nothing.
    #[test]
    #[ignore]
    fn probe_download() {
        let (landed, _) = fetch("HEAD", PAGE, None).unwrap();
        let tag = tag_of(&landed).unwrap();
        let (_, manifest) = fetch("GET", &asset(tag, MANIFEST), None).unwrap();
        println!("{landed} -> {tag}");
        for file in [INSTALLER, PROGRAM] {
            let checksum = checksum(std::str::from_utf8(&manifest).unwrap(), file).unwrap();
            let release = Release { version: tag.to_owned(), file, download: asset(tag, file), checksum };
            let steps = std::cell::RefCell::new(Vec::new());
            let (bytes, checksum) = download(&release, &|step| steps.borrow_mut().push(step)).unwrap();
            let steps = steps.into_inner();
            println!(
                "{file}: {} bytes, {checksum}, {} steps, first {:?}, last {:?}",
                bytes.len(),
                steps.len(),
                steps.first(),
                steps.last()
            );
            assert_eq!(&bytes[..2], b"MZ");
            assert_eq!(steps.last(), Some(&Step::Verify));
            assert!(matches!(steps[steps.len() - 2], Step::Download(done, Some(total)) if done == total && total == bytes.len() as u64));
        }
    }
}
