use super::*;

#[test]
fn roadmap_keys_are_not_available_to_the_file_based_signer() {
    let state = std::env::temp_dir().join(format!("roadmap-signing-{}", std::process::id()));
    let protected = state.join("roadmaps").join("repo");
    fs::create_dir_all(&protected).unwrap();
    let key = protected.join("grant");
    fs::write(&key, [42u8; 32]).unwrap();
    let other = state.join("other");
    fs::write(&other, [24u8; 32]).unwrap();
    assert!(reject_roadmap_signer(&state, &other).is_ok());
    assert!(reject_roadmap_signer(&state, &key).is_err());
    let alias = state.join("alias");
    std::os::unix::fs::symlink(&protected, &alias).unwrap();
    assert!(reject_roadmap_signer(&state, &alias.join("grant")).is_err());
    let link = state.join("another-key");
    fs::hard_link(&key, &link).unwrap();
    assert!(reject_roadmap_signer(&state, &link).is_err());
    fs::remove_dir_all(state).unwrap();
}
