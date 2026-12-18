use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_key_must_belong_to_the_expected_uid() {
    let dir = std::env::temp_dir().join(format!("gate-owner-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let key = dir.join("k.key");
    fs::write(&key, "k".repeat(40)).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let me = nix::unistd::Uid::current().as_raw();
    let path = key.to_str().unwrap();
    assert!(load_attestation_key_as(path, None, me).is_ok());
    let err = load_attestation_key_as(path, None, me.wrapping_add(1)).unwrap_err();
    assert!(err.contains("owned by the current user"), "{err}");
    fs::remove_dir_all(&dir).ok();
}
