use super::*;

fn cooldown_in(dir: &tempfile::TempDir) -> Cooldown {
    Cooldown {
        path: dir.path().join("cooldown"),
    }
}

#[test]
fn cooldown_expires_after_given_duration() {
    let dir = tempfile::tempdir().unwrap();
    let cooldown = cooldown_in(&dir);

    cooldown.start(1_000, 300);
    assert!(cooldown.is_active(1_299));
    assert!(!cooldown.is_active(1_300));
}

#[test]
fn missing_or_corrupt_state_file_means_no_cooldown() {
    let dir = tempfile::tempdir().unwrap();
    let cooldown = cooldown_in(&dir);
    assert!(!cooldown.is_active(1_000));

    fs::write(&cooldown.path, "not a number").unwrap();
    assert!(!cooldown.is_active(1_000));
}
