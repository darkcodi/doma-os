use super::*;

fn draft() -> Editor {
    let mut editor = Editor::new(Kind::Project);
    let number = editor.add(field::VALUE, "PORT");
    editor.line_mut(number).unwrap().now = Some(Secret::new("80\n\"80\"\\"));
    editor
}

#[test]
fn a_draft_comes_back_whole_and_shows_nothing() {
    let text = draft().draft().unwrap();
    assert!(!format!("{text:?}").contains("PORT"));
    // JSON has the values as Base64, so nothing in it is a copy with a backslash.
    assert!(!text.reveal().contains("\\"));
    let back = Editor::from_draft(&text, &[]).unwrap();
    assert_eq!(back.kind, Kind::Project);
    let value = back.lines.iter().find(|line| line.label == "PORT").unwrap();
    assert_eq!(value.now.as_ref().unwrap().reveal(), "80\n\"80\"\\");
}

#[test]
fn nonsense_from_another_version_is_no_draft() {
    for odd in [
        "",
        "7",
        "{\"kind\": \"login\"}",
        "{\"lines\": 3}",
        "{\"kind\": 3}",
    ] {
        assert!(
            Editor::from_draft(&Secret::new(odd), &[]).is_none(),
            "{odd}"
        );
    }
    let newer = "{\"kind\": \"login\", \"lines\": [{\"base\": \"hologram\", \"now\": \"eA==\", \"size\": 3}]}";
    assert!(Editor::from_draft(&Secret::new(newer), &[]).is_some());
}

#[test]
fn an_entry_that_has_gone_becomes_a_new_one() {
    let rows = doma_keys::fake::content::rows(&doma_keys::fake::content::now());
    let mut editor = draft();
    editor.id = Some(rows[0].id.clone());
    editor.lines[0].was = Some("title".into());
    // A secret that nobody had looked at went with it.
    editor.lines[2].now = None;
    let text = editor.draft().unwrap();
    let there = Editor::from_draft(&text, &rows).unwrap();
    assert_eq!(
        (there.id(), there.lines.len()),
        (Some(&rows[0].id), editor.lines.len())
    );
    let gone = Editor::from_draft(&text, &rows[1..]).unwrap();
    assert_eq!(
        (gone.id(), gone.lines.len()),
        (None, editor.lines.len() - 1)
    );
    assert!(gone.lines.iter().all(|line| line.was.is_none()));
}

#[test]
fn the_names_of_values_are_those_that_programs_take() {
    for good in ["PORT", "_x", "a1"] {
        assert!(is_a_name(good), "{good}");
    }
    for odd in ["", "1a", "A-B", "A B", "Ä"] {
        assert!(!is_a_name(odd), "{odd}");
    }
}

/// The screen locked before the value had come, so nobody knows it, and it can't go along to the new name.
#[test]
fn a_draft_with_a_value_that_never_came_keeps_its_name() {
    let rows = doma_keys::fake::content::rows(&doma_keys::fake::content::now());
    let mut editor = draft();
    editor.id = Some(rows[0].id.clone());
    let line = editor.lines.iter_mut().find(|line| line.label == "PORT");
    let line = line.unwrap();
    (line.was, line.now) = (Some("env/PORT".into()), None);
    line.label = "HARBOUR".into();
    editor.lines[0].now = Some(Secret::new("Shop"));
    let there = Editor::from_draft(&editor.draft().unwrap(), &rows).unwrap();
    let changes = there.changes();
    assert!(
        changes.iter().all(|(name, _)| !name.starts_with("env/")),
        "{changes:?}"
    );
}
