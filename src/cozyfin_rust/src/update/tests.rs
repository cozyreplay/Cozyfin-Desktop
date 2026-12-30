use super::*;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use std::io::{BufRead as _, BufReader};
use std::net::TcpListener;

const NEW: &[u8] = b"the new version";

fn key(seed: u8) -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
}

/// Serves `manifest`, signed, and one download the way GitHub does, and returns
/// the manifest's address.
fn serve(manifest: Option<String>, download: &'static [u8]) -> &'static str {
    let signature = manifest
        .as_ref()
        .map(|json| key(1).sign(json.as_bytes()).as_ref().to_vec());
    serve_signed(manifest, signature, download)
}

fn serve_signed(
    manifest: Option<String>,
    signature: Option<Vec<u8>>,
    download: &'static [u8],
) -> &'static str {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = String::new();
            let mut lines = BufReader::new(stream.try_clone().unwrap());
            lines.read_line(&mut request).unwrap();
            let mut header = String::new();
            while lines.read_line(&mut header).unwrap() > 2 {
                header.clear();
            }
            let file = if request.contains("latest.json.sig") {
                signature.as_deref()
            } else if request.contains("latest.json") {
                manifest.as_deref().map(str::as_bytes)
            } else {
                Some(download)
            };
            let (status, body) = file.map_or(("404 Not Found", &b""[..]), |body| ("200 OK", body));
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        }
    });
    Box::leak(format!("http://{address}/latest.json").into_boxed_str())
}

fn release(version: &str, sha256: &str) -> String {
    format!(
        r#"{{"version":"{version}","files":{{"{}":{{"name":"new.bin","size":{},"sha256":"{sha256}"}}}}}}"#,
        manifest::system(),
        NEW.len()
    )
}

fn worker(url: &'static str, install: Option<Install>, automatic: bool) -> Worker {
    let dir = tempfile::tempdir().unwrap();
    let directories =
        cozyfin_paths::Directories::new(Some(dir.path().into()), Some(dir.path().into()));
    let mut settings = Settings::load(&directories).unwrap();
    settings.set_automatic_updates(automatic);
    let writer = cozyfin_config::SettingsWriter::start(settings, |_| {}).unwrap();
    Worker {
        manifest_url: url,
        signing_key: Box::leak(key(1).public_key().as_ref().into()),
        running: "1.0.0",
        settings: writer.current(),
        install,
        status: watch::Sender::new(Status::Unchecked),
        found: None,
    }
}

fn after(worker: &mut Worker, command: Command) -> Status {
    worker.run(command);
    worker.status.borrow().clone()
}

#[test]
fn only_a_newer_release_is_offered() {
    for (version, status) in [
        ("0.9.0", Status::Current),
        ("1.0.0-beta", Status::Current),
        ("1.0.0", Status::Current),
        (
            "1.0.1",
            Status::Available(Version::new(1, 0, 1), Delivery::ByHand),
        ),
        (
            "1.10.0",
            Status::Available(Version::new(1, 10, 0), Delivery::ByHand),
        ),
    ] {
        let url = serve(Some(release(version, "")), NEW);
        let mut worker = worker(url, None, true);
        assert_eq!(after(&mut worker, Command::Check), status, "{version}");
    }
}

#[test]
fn a_missing_or_broken_manifest_is_a_failed_check_that_can_be_repeated() {
    let mut worker_404 = worker(serve(None, NEW), None, true);
    assert_eq!(
        after(&mut worker_404, Command::Check),
        Status::Failed("no release has been published yet".to_owned())
    );
    let mut broken = worker(serve(Some("<html>".to_owned()), NEW), None, true);
    assert!(matches!(
        after(&mut broken, Command::Check),
        Status::Failed(_)
    ));
    assert!(matches!(
        after(&mut broken, Command::Check),
        Status::Failed(_)
    ));
}

#[test]
fn only_the_owners_signature_is_accepted() {
    let json = release("1.0.1", "");
    let signed = |by: u8, text: &str| Some(key(by).sign(text.as_bytes()).as_ref().to_vec());
    let check = |signature| {
        let url = serve_signed(Some(json.clone()), signature, NEW);
        after(&mut worker(url, None, true), Command::Check)
    };
    let refused = Status::Failed(UpdateError::Signature.to_string());
    assert_eq!(
        check(None),
        Status::Failed(UpdateError::Unsigned.to_string())
    );
    assert_eq!(check(signed(2, &json)), refused);
    assert_eq!(check(signed(1, &release("1.0.0", ""))), refused);
    assert_eq!(check(Some(Vec::new())), refused);
    assert_eq!(
        check(signed(1, &json)),
        Status::Available(Version::new(1, 0, 1), Delivery::ByHand)
    );
}

#[test]
fn the_app_carries_a_whole_key() {
    assert_eq!(SIGNING_KEY.len(), ring::signature::ED25519_PUBLIC_KEY_LEN);
}

#[cfg(target_os = "linux")]
mod appimage {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;

    fn image() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("Cozyfin.AppImage");
        std::fs::write(&image, "old").unwrap();
        std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, image)
    }

    fn files(dir: &tempfile::TempDir) -> usize {
        std::fs::read_dir(dir.path()).unwrap().count()
    }

    #[test]
    fn an_automatic_check_replaces_the_app_and_keeps_it_executable() {
        let (dir, image) = image();
        let url = serve(Some(release("1.1.0", &hex(&Sha256::digest(NEW)))), NEW);
        let mut worker = worker(url, Some(Install::AppImage(image.clone())), true);
        let ready = Status::Ready(Version::new(1, 1, 0));
        assert_eq!(after(&mut worker, Command::Check), ready);
        assert_eq!(std::fs::read(&image).unwrap(), NEW);
        let mode = std::fs::metadata(&image).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert_eq!(files(&dir), 1);
        // A press that was already on its way does not start over.
        assert_eq!(after(&mut worker, Command::Check), ready);
    }

    #[test]
    fn without_automatic_updates_it_waits_to_be_told() {
        let (_dir, image) = image();
        let url = serve(Some(release("1.1.0", &hex(&Sha256::digest(NEW)))), NEW);
        let mut worker = worker(url, Some(Install::AppImage(image.clone())), false);
        assert_eq!(
            after(&mut worker, Command::Check),
            Status::Available(Version::new(1, 1, 0), Delivery::InApp)
        );
        assert_eq!(std::fs::read(&image).unwrap(), b"old");
        assert_eq!(
            after(&mut worker, Command::Install),
            Status::Ready(Version::new(1, 1, 0))
        );
        assert_eq!(std::fs::read(&image).unwrap(), NEW);
    }

    #[test]
    fn a_download_that_is_not_the_released_file_is_never_installed() {
        for served in [
            &b"something else!"[..],
            b"short",
            b"longer than the release",
        ] {
            let (dir, image) = image();
            let url = serve(Some(release("1.1.0", &hex(&Sha256::digest(NEW)))), served);
            let mut worker = worker(url, Some(Install::AppImage(image.clone())), true);
            assert!(matches!(
                after(&mut worker, Command::Check),
                Status::Failed(_)
            ));
            assert_eq!(std::fs::read(&image).unwrap(), b"old");
            assert_eq!(files(&dir), 1);
        }
    }
}
