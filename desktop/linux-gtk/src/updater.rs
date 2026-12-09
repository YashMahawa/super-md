//! How this copy of Super MD is updated.
//!
//! Package installs (deb, rpm, pacman, AUR, Flatpak) are updated by their
//! package manager; the app only says so and gives that family's command. An AppImage
//! updates itself: it downloads the new AppImage from the GitHub release,
//! checks it against `SHA256SUMS-linux`, whose Ed25519 signature
//! (`SHA256SUMS-linux.sig`) must verify with the release key built into
//! the app, and only then replaces itself in place.
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

const PUBLIC_KEY: &str = include_str!("../../../packaging/keys/update-signing.pub");
pub(crate) const SUMS: &str = "SHA256SUMS-linux";
pub(crate) const SIGNATURE: &str = "SHA256SUMS-linux.sig";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// Super MD's apt repository (or a downloaded .deb).
    Deb,
    /// Super MD's dnf repository (or a downloaded .rpm).
    Rpm,
    /// Super MD's pacman repository.
    Pacman,
    /// The AUR's super-md-bin.
    Arch,
    Flatpak,
    AppImage,
    /// A tarball, preview or development build: update by hand.
    Manual,
}

/// Which installer owns this copy.
pub(crate) fn kind() -> Kind {
    if appimage().is_some() {
        return Kind::AppImage;
    }
    if std::env::var_os("FLATPAK_ID").is_some() {
        return Kind::Flatpak;
    }
    let marker = std::env::current_exe().ok().map(|exe| exe.with_file_name("install-kind"));
    match marker.and_then(|path| std::fs::read_to_string(path).ok()).as_deref().map(str::trim) {
        Some("deb") => Kind::Deb,
        Some("rpm") => Kind::Rpm,
        Some("pacman") => Kind::Pacman,
        Some("arch") => Kind::Arch,
        Some("flatpak") => Kind::Flatpak,
        _ => Kind::Manual,
    }
}

/// The running AppImage file, when this is one.
pub(crate) fn appimage() -> Option<PathBuf> {
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let dir = PathBuf::from(std::env::var_os("APPDIR")?);
    let exe = std::env::current_exe().ok()?;
    (exe.starts_with(dir) && image.is_file()).then_some(image)
}

/// The package-manager command that installs updates.
pub(crate) fn package_command(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Deb => Some("sudo apt update && sudo apt install reze"),
        Kind::Rpm => Some("sudo dnf upgrade --refresh reze"),
        Kind::Pacman => Some("sudo pacman -Syu"),
        Kind::Arch => Some("yay -Syu reze-bin"),
        Kind::Flatpak => Some("flatpak update dev.agichaos.Reze"),
        Kind::AppImage | Kind::Manual => None,
    }
}

/// The first line under the shebang of the launcher install.sh writes.
/// Super MD's installer (before the rename to Reze) wrote the old marker.
const INSTALLER_MARKERS: [&str; 2] = ["# Installed by the Reze installer", "# Installed by the Super MD installer"];
/// Reze's ID, and Super MD's from before the rename.
const APP_IDS: [&str; 2] = ["dev.agichaos.Reze", "dev.supermd.SuperMD"];

/// A system package (deb, rpm, pacman) is installed under `root`.
fn system_install_in(root: &Path) -> bool {
    APP_IDS.iter().any(|id| root.join("usr/share/applications").join(format!("{id}.desktop")).is_file())
        || ["usr/lib/reze/install-kind", "usr/lib/super-md/install-kind"].iter().any(|kind| root.join(kind).is_file())
}

/// A per-user install in ~/.local: the installer's AppImage or launcher, or
/// a menu entry the AppImage or tarball added for itself.
fn user_install_in(home: &Path, data: &Path) -> bool {
    let ours = |launcher: PathBuf| {
        std::fs::read_to_string(launcher).is_ok_and(|text| {
            text.lines().nth(1).is_some_and(|line| INSTALLER_MARKERS.iter().any(|marker| line.starts_with(marker)))
        })
    };
    home.join(".local/lib/reze/Reze.AppImage").exists()
        || home.join(".local/lib/super-md/Super-MD.AppImage").exists()
        || APP_IDS.iter().any(|id| data.join("applications").join(format!("{id}.desktop")).exists())
        || ours(home.join(".local/bin/reze"))
        || ours(home.join(".local/bin/super-md"))
}

/// Super MD is installed both by the package manager and per user; the
/// per-user copy comes first in the launcher and on PATH, so it runs.
pub(crate) fn installed_twice() -> bool {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return false };
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute()).unwrap_or_else(|| home.join(".local/share"));
    system_install_in(Path::new("/")) && user_install_in(&home, &data)
}

/// The launcher script next to this binary (`super-md` before the rename to
/// Reze): `reze remove-user-install` moves the per-user install aside.
pub(crate) fn launcher_script() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    ["reze", "super-md"].into_iter().map(|name| exe.with_file_name(name)).find(|path| path.is_file())
}

/// The release's AppImage asset name.
pub(crate) fn appimage_asset(version: &str) -> String {
    format!("Reze-{version}-x86_64.AppImage")
}

pub(crate) fn asset_url(version: &str, name: &str) -> String {
    format!("https://github.com/YashMahawa/reze/releases/download/v{version}/{name}")
}

fn public_key() -> Result<VerifyingKey, String> {
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, PUBLIC_KEY.trim())
        .map_err(|_| "The built-in update key is damaged".to_owned())?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| "The built-in update key is damaged".to_owned())?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| "The built-in update key is damaged".to_owned())
}

/// The expected SHA-256 of `name`, if `sums` is signed by the release key.
pub(crate) fn signed_digest(sums: &[u8], signature: &[u8], name: &str) -> Result<String, String> {
    let signature: [u8; 64] = signature.try_into().map_err(|_| "The update signature is malformed".to_owned())?;
    public_key()?
        .verify(sums, &Signature::from_bytes(&signature))
        .map_err(|_| "The update's signature does not match Reze's release key".to_owned())?;
    let text = std::str::from_utf8(sums).map_err(|_| "The checksum list is not text".to_owned())?;
    text.lines()
        .filter_map(|line| {
            let (digest, file) = line.split_once(char::is_whitespace)?;
            Some((digest, file.trim().trim_start_matches('*')))
        })
        .find(|(digest, file)| *file == name && digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|(digest, _)| digest.to_ascii_lowercase())
        .ok_or_else(|| format!("{name} is not in the signed checksum list"))
}

pub(crate) fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Verify the downloaded `staged` AppImage and atomically put it in place
/// of `target`, keeping the old one as `target.previous` until it works.
pub(crate) fn install_appimage(staged: &Path, target: &Path, sums: &[u8], signature: &[u8], name: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let expected = signed_digest(sums, signature, name)?;
    let actual = sha256_file(staged).map_err(|error| error.to_string())?;
    if actual != expected {
        return Err("The downloaded AppImage does not match its signed checksum".into());
    }
    let mut header = [0u8; 4];
    std::fs::File::open(staged).and_then(|mut file| file.read_exact(&mut header)).map_err(|error| error.to_string())?;
    if &header != b"\x7fELF" {
        return Err("The download is not an AppImage".into());
    }
    std::fs::set_permissions(staged, std::fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())?;
    let previous = target.with_extension("AppImage.previous");
    let _ = std::fs::remove_file(&previous);
    std::fs::hard_link(target, &previous).or_else(|_| std::fs::copy(target, &previous).map(|_| ())).ok();
    std::fs::rename(staged, target).map_err(|error| error.to_string())
}

/// Let the new AppImage refresh its launcher entry, icons and file types
/// now (it also does so on its next start); best effort.
pub(crate) fn refresh_desktop_entry(target: &Path) {
    let child = std::process::Command::new(target)
        .args(["desktop-integration", "--if-needed"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || drop(child.wait()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn each_package_family_gets_its_own_update_command() {
        assert!(package_command(Kind::Deb).unwrap().contains("apt"));
        assert!(package_command(Kind::Rpm).unwrap().contains("dnf"));
        assert!(package_command(Kind::Pacman).unwrap().starts_with("sudo pacman -Syu"));
        assert!(package_command(Kind::Arch).unwrap().contains("reze-bin"));
        assert!(package_command(Kind::Deb).unwrap().ends_with("install reze"));
        assert_eq!(package_command(Kind::AppImage), None);
        assert_eq!(package_command(Kind::Manual), None);
    }

    #[test]
    fn a_user_install_next_to_a_package_is_found() {
        let root = std::env::temp_dir().join(format!("supermd-twice-{}", std::process::id()));
        let (system, home) = (root.join("system"), root.join("home"));
        let data = home.join(".local/share");
        std::fs::create_dir_all(system.join("usr/lib/super-md")).unwrap();
        std::fs::create_dir_all(system.join("usr/lib/reze")).unwrap();
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        assert!(!system_install_in(&system));
        std::fs::write(system.join("usr/lib/reze/install-kind"), "pacman\n").unwrap();
        assert!(system_install_in(&system));
        std::fs::remove_file(system.join("usr/lib/reze/install-kind")).unwrap();
        // A Super MD package from before the rename.
        std::fs::write(system.join("usr/lib/super-md/install-kind"), "pacman\n").unwrap();
        assert!(system_install_in(&system));
        // Someone else's super-md command is not a Super MD user install.
        std::fs::write(home.join(".local/bin/super-md"), "#!/bin/sh\nexec other-app\n").unwrap();
        assert!(!user_install_in(&home, &data));
        std::fs::write(home.join(".local/bin/super-md"), "#!/bin/sh\n# Installed by the Super MD installer; runs the AppImage.\n").unwrap();
        assert!(user_install_in(&home, &data));
        std::fs::remove_file(home.join(".local/bin/super-md")).unwrap();
        std::fs::write(home.join(".local/bin/reze"), "#!/bin/sh\n# Installed by the Reze installer; runs the AppImage.\n").unwrap();
        assert!(user_install_in(&home, &data));
        std::fs::remove_file(home.join(".local/bin/reze")).unwrap();
        std::fs::create_dir_all(data.join("applications")).unwrap();
        std::fs::write(data.join("applications/dev.agichaos.Reze.desktop"), "[Desktop Entry]\n").unwrap();
        assert!(user_install_in(&home, &data));
        std::fs::remove_file(data.join("applications/dev.agichaos.Reze.desktop")).unwrap();
        std::fs::write(data.join("applications/dev.supermd.SuperMD.desktop"), "[Desktop Entry]\n").unwrap();
        assert!(user_install_in(&home, &data));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_release_key_is_a_valid_ed25519_key() {
        public_key().unwrap();
    }

    #[test]
    fn only_correctly_signed_listed_files_are_accepted() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let sums = format!("{}  Reze-1.2.3-x86_64.AppImage\n{}  other\n", "ab".repeat(32), "cd".repeat(32));
        let good = key.sign(sums.as_bytes()).to_bytes();
        // The test key is not the release key.
        assert!(signed_digest(sums.as_bytes(), &good, "Reze-1.2.3-x86_64.AppImage").unwrap_err().contains("release key"));
        assert!(signed_digest(sums.as_bytes(), &good[..10], "x").unwrap_err().contains("malformed"));
    }

    #[test]
    fn verifies_and_swaps_with_a_signature_from_the_release_key() {
        // Signing needs the private key, which only CI and the maintainer
        // hold: set SUPERMD_UPDATE_TEST_SIGNATURE to try a real signed list.
        let folder = tempfile::tempdir().unwrap();
        let staged = folder.path().join("new.AppImage");
        std::fs::write(&staged, b"\x7fELF fake").unwrap();
        let target = folder.path().join("Super-MD.AppImage");
        std::fs::write(&target, b"\x7fELF old").unwrap();
        let digest = sha256_file(&staged).unwrap();
        let sums = format!("{digest}  Reze-9.9.9-x86_64.AppImage\n");
        let error = install_appimage(&staged, &target, sums.as_bytes(), &[0u8; 64], "Reze-9.9.9-x86_64.AppImage").unwrap_err();
        assert!(error.contains("release key"), "{error}");
        assert_eq!(std::fs::read(&target).unwrap(), b"\x7fELF old");
        if let (Ok(sums), Ok(signature)) = (
            std::env::var("SUPERMD_UPDATE_TEST_SUMS"),
            std::env::var("SUPERMD_UPDATE_TEST_SIGNATURE"),
        ) {
            let sums = std::fs::read(sums).unwrap();
            let signature = std::fs::read(signature).unwrap();
            let name = std::env::var("SUPERMD_UPDATE_TEST_NAME").unwrap();
            let file = std::env::var("SUPERMD_UPDATE_TEST_FILE").unwrap();
            std::fs::copy(file, &staged).unwrap();
            install_appimage(&staged, &target, &sums, &signature, &name).unwrap();
            assert!(folder.path().join("Super-MD.AppImage.previous").exists());
        }
    }
}
