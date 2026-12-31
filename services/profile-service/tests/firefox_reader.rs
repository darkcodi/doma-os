//! The program that reads the files of Firefox, as it comes with the service. `crates/firefox-files/tests` has everything that can be in them.

use doma_firefox_files::reader::{Open, look, prepare, testing};
use doma_firefox_files::{File, Place, Prepared, Wish};
use std::io::{Seek, Write};

#[test]
fn it_starts_without_any_rights_and_answers() {
    testing::read_with(env!("CARGO_BIN_EXE_doma-firefox-reader").into());
    let mut version = tempfile::tempfile().unwrap();
    version.write_all(b"LastVersion=162.0.2_1/1\n").unwrap();
    version.rewind().unwrap();
    let files = Open::from([(File::Compatibility, &version)]);
    let found = look(&files, &Place::default()).unwrap();
    assert_eq!(found.last_version.as_deref(), Some("162.0.2_1/1"));
    assert_eq!(
        prepare(&Open::new(), &Wish::default()),
        Ok(Prepared::default())
    );
}
