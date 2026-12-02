use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use source_tree_example::{address, address_ignoring_names, changed};

/// A copy of `sample/` in a fresh temporary directory, removed on drop.
struct Copy(PathBuf);

impl Copy {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("source-tree-example-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst));
        let root = std::env::temp_dir().join(name);
        copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("sample"), &root);
        Copy(root)
    }

    fn app(&self) -> PathBuf {
        self.0.join("app")
    }

    /// Replace the file at `path` below the copy with `edit` applied to it.
    fn edit(&self, path: &str, edit: impl FnOnce(String) -> String) {
        let file = self.0.join(path);
        fs::write(&file, edit(fs::read_to_string(&file).unwrap())).unwrap();
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn manifest_formatting_does_not_change_the_address() {
    let (before, after) = (Copy::new(), Copy::new());
    fs::write(
        after.0.join("app/package.toml"),
        "# Dependencies first, and a comment.\n\n\n[dependencies]\n\nutil = { path = \"../util\" } # the helpers\n\n\
         [package]\n\nversion = \"0.1.0\"   # keep in step with util\ndescription = \"A different description\"\nname = \"app\"\n",
    )
    .unwrap();
    assert_eq!(address(&before.app()).unwrap(), address(&after.app()).unwrap());
    assert!(changed(&before.app(), &after.app()).unwrap().is_empty());
}

#[test]
fn a_changed_source_byte_changes_the_address() {
    let (before, after) = (Copy::new(), Copy::new());
    after.edit("app/src/main.fe", |text| text.replace("21", "22"));
    assert_ne!(address(&before.app()).unwrap(), address(&after.app()).unwrap());
    assert_eq!(changed(&before.app(), &after.app()).unwrap(), ["file changed: src/main.fe"]);
}

#[test]
fn a_changed_dependency_changes_the_dependent() {
    let (before, after) = (Copy::new(), Copy::new());
    after.edit("util/src/lib.fe", |text| text.replace("* 2", "* 3"));
    assert_ne!(address(&before.app()).unwrap(), address(&after.app()).unwrap());
    assert_eq!(changed(&before.app(), &after.app()).unwrap(), ["dependency changed: util"]);
}

#[test]
fn a_renamed_file_keeps_the_names_ignored_address() {
    let (before, after) = (Copy::new(), Copy::new());
    fs::rename(after.0.join("app/src/shapes.fe"), after.0.join("app/src/geometry.fe")).unwrap();
    assert_ne!(address(&before.app()).unwrap(), address(&after.app()).unwrap());
    assert_eq!(
        address_ignoring_names(&before.app()).unwrap(),
        address_ignoring_names(&after.app()).unwrap()
    );
}

#[test]
fn line_endings_are_normalized() {
    let (before, after) = (Copy::new(), Copy::new());
    after.edit("app/src/main.fe", |text| text.replace('\n', "\r\n"));
    assert_eq!(address(&before.app()).unwrap(), address(&after.app()).unwrap());
}

#[test]
fn version_change_changes_the_address() {
    let (before, after) = (Copy::new(), Copy::new());
    after.edit("app/package.toml", |text| text.replace("0.1.0", "0.1.1"));
    assert_ne!(address(&before.app()).unwrap(), address(&after.app()).unwrap());
    assert_eq!(changed(&before.app(), &after.app()).unwrap(), ["package version changed: 0.1.0 to 0.1.1"]);
}

#[test]
fn a_dependency_cycle_is_an_error() {
    let copy = Copy::new();
    // util now depends on app, which depends on util.
    copy.edit("util/package.toml", |text| text + "\n[dependencies]\napp = { path = \"../app\" }\n");
    let error = address(&copy.app()).unwrap_err();
    assert!(error.to_string().contains("dependency cycle"), "{error}");
}
