//! The `mkv2toml` command line: where specs are written.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use mkvstub_core::{
    build,
    spec::{SCHEMA_URL, Spec},
};

/// A fresh directory for one test.
fn directory(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("mkv2toml")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a small MKV file into a directory.
fn mkv(dir: &Path, name: &str) -> PathBuf {
    let spec = Spec::from_toml("[[video]]\ncodec = \"avc\"\n").unwrap();
    let path = dir.join(name);
    fs::write(&path, build(&spec).unwrap()).unwrap();
    path
}

fn mkv2toml(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mkv2toml"))
        .args(args)
        .output()
        .unwrap()
}

/// Whether the text is the spec for [`mkv`]'s files, linked to the
/// schema.
fn is_spec(text: &str) -> bool {
    text.starts_with(&format!(
        "#:schema {SCHEMA_URL}\n\n[[video]]\ncodec = \"avc\"\n"
    ))
}

#[test]
fn specs_are_written_next_to_each_file() {
    let dir = directory("next_to_each_file");
    let a = mkv(&dir, "a.mkv");
    let b = mkv(&dir, "b.mkv");
    let output = mkv2toml(&[&a, &b]);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    for name in ["a.mkv.toml", "b.mkv.toml"] {
        assert!(is_spec(&fs::read_to_string(dir.join(name)).unwrap()));
    }
}

#[test]
fn output_names_the_spec_file() {
    let dir = directory("output_names_the_spec_file");
    let a = mkv(&dir, "a.mkv");
    let spec = dir.join("spec.toml");
    let output = mkv2toml(&[Path::new("--output"), &spec, &a]);
    assert!(output.status.success());
    assert!(is_spec(&fs::read_to_string(spec).unwrap()));
    assert!(!dir.join("a.mkv.toml").exists());
}

#[test]
fn a_dash_writes_to_standard_output() {
    let dir = directory("a_dash_writes_to_standard_output");
    let a = mkv(&dir, "a.mkv");
    let output = mkv2toml(&[Path::new("-o"), Path::new("-"), &a]);
    assert!(output.status.success());
    assert!(is_spec(&String::from_utf8(output.stdout).unwrap()));
    assert!(!dir.join("a.mkv.toml").exists());
}

#[test]
fn output_needs_a_single_file() {
    let dir = directory("output_needs_a_single_file");
    let a = mkv(&dir, "a.mkv");
    let b = mkv(&dir, "b.mkv");
    let output = mkv2toml(&[Path::new("-o"), Path::new("-"), &a, &b]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("--output can only be given with a single file"));
    assert!(output.stdout.is_empty());
}

#[test]
fn files_that_cant_be_read_dont_stop_the_others() {
    let dir = directory("files_that_cant_be_read");
    let missing = dir.join("missing.mkv");
    let a = mkv(&dir, "a.mkv");
    let output = mkv2toml(&[&missing, &a]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("couldn't open"), "{stderr}");
    assert!(is_spec(
        &fs::read_to_string(dir.join("a.mkv.toml")).unwrap()
    ));
}

#[test]
fn existing_specs_are_kept_unless_overwriting() {
    let dir = directory("existing_specs_are_kept");
    let a = mkv(&dir, "a.mkv");
    let b = mkv(&dir, "b.mkv");
    let spec = dir.join("a.mkv.toml");
    fs::write(&spec, "mine").unwrap();
    let output = mkv2toml(&[&a, &b]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("already exists")
            && stderr.contains("use --overwrite to replace it"),
        "{stderr}"
    );
    assert_eq!(fs::read_to_string(&spec).unwrap(), "mine");
    // The other file is still converted.
    assert!(is_spec(
        &fs::read_to_string(dir.join("b.mkv.toml")).unwrap()
    ));

    for flag in ["--overwrite", "-f"] {
        fs::write(&spec, "mine").unwrap();
        let output = mkv2toml(&[Path::new(flag), &a]);
        assert!(output.status.success());
        assert!(is_spec(&fs::read_to_string(&spec).unwrap()));
    }
}

#[test]
fn output_files_are_kept_unless_overwriting() {
    let dir = directory("output_files_are_kept");
    let a = mkv(&dir, "a.mkv");
    let spec = dir.join("spec.toml");
    fs::write(&spec, "mine").unwrap();
    let output = mkv2toml(&[Path::new("-o"), &spec, &a]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fs::read_to_string(&spec).unwrap(), "mine");
    let output = mkv2toml(&[Path::new("-f"), Path::new("-o"), &spec, &a]);
    assert!(output.status.success());
    assert!(is_spec(&fs::read_to_string(&spec).unwrap()));
}
