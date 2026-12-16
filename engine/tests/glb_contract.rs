use std::process::Command;

#[test]
fn glb_contract_holds_for_the_standard_tyre_and_origin() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let out = Command::new("node")
        .arg("dashboard/replay/glb_contract.test.mjs")
        .current_dir(&root)
        .output()
        .expect("node");
    assert!(
        out.status.success(),
        "glb contract\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn home_copy_hides_coordinates_and_the_tiles_note() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let out = Command::new("node")
        .arg("dashboard/home/copy.test.mjs")
        .current_dir(&root)
        .output()
        .expect("node");
    assert!(
        out.status.success(),
        "home copy\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
