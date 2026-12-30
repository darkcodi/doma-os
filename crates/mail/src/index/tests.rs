use super::*;

const ACCOUNT: &str = "reader@example.invalid";
fn state(uid: u32) -> SearchState {
    SearchState {
        uid,
        number: 10_000 + u64::from(uid),
        unread: true,
        inbox: uid % 2 == 1,
    }
}
fn record(uid: u32, body: &str) -> SearchRecord {
    let id = Id {
        uid,
        validity: 17,
        account: ACCOUNT.into(),
        all_mail: true,
    };
    let mut record = SearchRecord {
        number: state(uid).number,
        inbox: state(uid).inbox,
        ..SearchRecord::default()
    };
    let m = &mut record.message;
    m.header = Header {
        id,
        unread: true,
        date: i64::from(uid),
        subject: "Quarterly report".into(),
        sender: "Alex Doe".into(),
        from: "alex+work@example.invalid".into(),
    };
    m.body = body.into();
    m.html = Some("<img src='https://example.invalid/never'>".into());
    m.addresses.to = "reader@example.invalid".into();
    m.addresses.cc = "copy@example.invalid".into();
    m.attachments.push("never-index-this-file.pdf".into());
    record
}

fn fixture() -> (tempfile::TempDir, MailIndex) {
    let tmp = tempfile::tempdir().unwrap();
    let index = MailIndex::at(&Storage(tmp.path().into()), ACCOUNT).unwrap();
    (tmp, index)
}

#[test]
fn search_queries_find_exact_phrases_addresses_fields_and_typos() {
    let (_tmp, mut index) = fixture();
    index.reconcile(17, &[state(1), state(2)]).unwrap();
    let mut a = record(1, "Café. The budget review starts tomorrow. Lighthouse");
    a.cc = "Design Team".into();
    a.other = "Additional correspondent".into();
    let b = record(2, "Review of the budgets. Lighthouses");
    index.commit(&[a, b]).unwrap();
    for (q, expected) in [
        ("the", 2),
        ("subject:quart from:alex", 2),
        ("cc:team", 1),
        ("to:copy@example.invalid", 2),
        ("from:alex+work@example.invalid", 2),
        ("from:alex@example.invalid", 0),
        ("alex+work", 2),
        ("to:alex", 0),
        ("cc:reader", 0),
        ("subject:budget", 0),
        ("from:\"Alex Doe\"", 2),
        ("ligh", 2),
        ("lighthosue", 1),
        ("lightouse", 1),
        ("xlighthouse", 1),
        ("lighthousx", 1),
        ("\"lighthosue\"", 0),
        ("\"lighthouse\"", 1),
        ("\"ligh\"", 0),
        ("\"budget review\"", 1),
        ("\"review budget\"", 0),
        ("from:alex \"budget review\"", 1),
        ("CAFE\u{301}", 1),
        ("correspondent", 1),
        ("never", 0),
        ("from:else@example.invalid", 0),
    ] {
        assert_eq!(
            index.search(q, false, 0, 50).unwrap().total,
            expected,
            "{q}"
        );
    }
}

#[test]
fn committed_batches_resume_offline_and_open_in_newest_first_pages() {
    let (tmp, mut writer) = fixture();
    let live: Vec<_> = (1..=300).map(state).collect();
    writer.reconcile(17, &live).unwrap();
    let batch = |first: u32| {
        (first..first + 100)
            .map(|uid| record(uid, "The body stays here."))
            .collect::<Vec<_>>()
    };
    writer.commit(&batch(201)).unwrap();
    drop(writer);
    let store = Storage(tmp.path().into());
    let mut reader = MailIndex::at(&store, ACCOUNT).unwrap();
    assert_eq!(
        reader.progress(),
        SearchProgress {
            indexed: 100,
            total: 300
        }
    );
    assert!(reader.contains(&state(215)));
    assert!(!reader.contains(&state(99)));
    let mut writer = MailIndex::at(&store, ACCOUNT).unwrap();
    writer.commit(&batch(201)).unwrap();
    writer.commit(&batch(1)).unwrap();
    writer.commit(&batch(101)).unwrap();
    assert_eq!(reader.search("stays", false, 0, 1).unwrap().total, 100);
    reader.reload().unwrap();
    assert_eq!(
        reader.progress(),
        SearchProgress {
            indexed: 300,
            total: 300
        }
    );
    let page = reader.search("body", false, 298, 50).unwrap();
    assert_eq!(page.total, 300);
    assert_eq!(
        page.hits
            .iter()
            .map(|h| h.header.id.uid)
            .collect::<Vec<_>>(),
        [2, 1]
    );
    let inbox = reader.search("body", true, 0, 10).unwrap();
    assert_eq!(inbox.total, 150);
    assert_eq!(inbox.hits[0].header.id.uid, 299);
    assert!(inbox.hits.iter().all(|h| h.inbox));
    let mut saved = record(299, "The body stays here.").message;
    saved.html = None;
    assert_eq!(reader.read(&saved.header.id).unwrap(), saved);
    assert_eq!(
        reader.search_while("body", true, 0, 10, || false),
        Err(Error::Cancelled)
    );
}

#[test]
fn membership_changes_replace_flags_drop_removed_text_and_reset_old_uid_validity() {
    let (tmp, mut index) = fixture();
    let store = Storage(tmp.path().into());
    index
        .reconcile(17, &[state(1), state(2), state(2)])
        .unwrap();
    let one = record(1, "Remove this confidential phrase");
    let two = record(2, "Another message");
    index
        .commit(&[one.clone(), two.clone(), two.clone()])
        .unwrap();
    let mut stale = MailIndex::at(&store, ACCOUNT).unwrap();
    index.change(one.number, None).unwrap();
    assert_eq!(stale.change(two.number, Some(false)), Err(Error::Changed));
    assert_eq!(index.read(&one.message.header.id), Err(Error::Changed));
    let mut changed = state(2);
    changed.unread = false;
    changed.inbox = true;
    index.reconcile(17, &[changed]).unwrap();
    stale.reload().unwrap();
    let answer = stale.search("another", true, 0, 1).unwrap();
    assert!(!answer.hits[0].header.unread);
    assert!(!stale.read(&two.message.header.id).unwrap().header.unread);
    assert_eq!(stale.search("confidential", false, 0, 1).unwrap().total, 0);
    for file in fs::read_dir(&index.dir).unwrap() {
        let bytes = fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(12).any(|w| w == b"confidential"));
    }
    index.reconcile(18, &[state(2)]).unwrap();
    assert_eq!(
        index.progress(),
        SearchProgress {
            indexed: 0,
            total: 1
        }
    );
    assert_eq!(index.read(&two.message.header.id), Err(Error::Changed));
    assert_eq!(index.commit(&[two]), Err(Error::Changed));
}

#[test]
fn mixed_accounts_inbox_ids_and_an_erased_folder_are_never_accepted() {
    let (tmp, mut index) = fixture();
    let store = Storage(tmp.path().into());
    let other = "other@example.invalid";
    index.reconcile(17, &[state(1), state(2)]).unwrap();
    let first = record(1, "Private mailbox");
    let mut wrong = record(2, "Another account");
    wrong.message.header.id.account = other.into();
    assert_eq!(index.commit(&[first.clone(), wrong]), Err(Error::Changed));
    assert_eq!(index.progress().indexed, 0);
    index.commit(std::slice::from_ref(&first)).unwrap();
    let mut inbox_id = first.message.header.id.clone();
    inbox_id.all_mail = false;
    assert_eq!(index.read(&inbox_id), Err(Error::Changed));
    let mut elsewhere = MailIndex::at(&store, other).unwrap();
    elsewhere.reconcile(17, &[state(1)]).unwrap();
    assert_eq!(
        elsewhere.read(&first.message.header.id),
        Err(Error::Changed)
    );
    assert_eq!(
        fs::metadata(&index.dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for file in fs::read_dir(&index.dir).unwrap() {
        let file = file.unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(
            !fs::read(file.path())
                .unwrap()
                .windows(4)
                .any(|b| b == b"<img")
        );
    }
    store.erase(ACCOUNT).unwrap();
    let clean = MailIndex::at(&store, ACCOUNT).unwrap();
    assert_eq!(index.read(&first.message.header.id), Err(Error::Account));
    assert_eq!(
        index.commit(&[record(2, "late reply")]),
        Err(Error::Account)
    );
    assert_eq!(clean.progress(), SearchProgress::default());
}

#[test]
fn opening_search_results_never_creates_or_recreates_a_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Storage(tmp.path().into());
    assert!(MailIndex::existing(&store, ACCOUNT).unwrap().is_none());
    assert!(!store.folder(ACCOUNT).exists());
    let mut writer = MailIndex::at(&store, ACCOUNT).unwrap();
    assert!(MailIndex::existing(&store, ACCOUNT).unwrap().is_none());
    writer.reconcile(17, &[state(1)]).unwrap();
    let reader = MailIndex::existing(&store, ACCOUNT).unwrap().unwrap();
    assert_eq!(
        reader.progress(),
        SearchProgress {
            indexed: 0,
            total: 1
        }
    );
    store.erase(ACCOUNT).unwrap();
    assert_eq!(reader.search("hello", false, 0, 50), Err(Error::Account));
    assert!(MailIndex::existing(&store, ACCOUNT).unwrap().is_none());
    assert!(!store.folder(ACCOUNT).exists());
}

#[test]
fn broad_prefixes_keep_field_and_phrase_boundaries_and_near_spellings() {
    let (tmp, mut index) = fixture();
    let vocabulary = (0..600)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut a = record(1, "word0 word1");
    a.message.header.subject = vocabulary.clone();
    let mut b = record(2, "ward");
    b.message.header.from = "alex@example.invalid".into();
    let c = record(3, &vocabulary);
    index
        .reconcile(17, &[state(1), state(2), state(3)])
        .unwrap();
    index.commit(&[a, b, c]).unwrap();
    let reopened = MailIndex::at(&Storage(tmp.path().into()), ACCOUNT).unwrap();
    for (q, want) in [
        ("w", 3),
        ("wor", 2),
        ("word", 3),
        ("subject:word", 1),
        ("word23", 2),
        ("word599", 2),
        ("word700", 0),
        ("\"word\"", 0),
        ("\"word99 word100\"", 2),
        ("\"word99 word101\"", 0),
    ] {
        assert_eq!(reopened.search(q, false, 0, 50).unwrap().total, want, "{q}");
    }
}

#[test]
fn a_batch_written_before_prefix_summaries_still_opens_and_matches() {
    let (tmp, mut index) = fixture();
    index.reconcile(17, &[state(1)]).unwrap();
    index.commit(&[record(1, "The lighthouse keeper")]).unwrap();
    let batch = path(&index.dir, index.batches[0].id);
    drop(index);
    let mut bytes = fs::read(&batch).unwrap();
    let end = bytes.len() - 4;
    let len = u32::from_le_bytes(bytes[end..].try_into().unwrap()) as usize;
    let mut footer: serde_json::Value = serde_json::from_slice(&bytes[end - len..end]).unwrap();
    let map = footer.as_object_mut().unwrap();
    map.remove("prefixes");
    map.remove("letters");
    let old = serde_json::to_vec(&footer).unwrap();
    bytes.truncate(end - len);
    bytes.extend(&old);
    bytes.extend((old.len() as u32).to_le_bytes());
    fs::write(batch, bytes).unwrap();
    let reader = MailIndex::existing(&Storage(tmp.path().into()), ACCOUNT)
        .unwrap()
        .unwrap();
    for q in ["ligh", "lighthose", "\"lighthouse keeper\""] {
        assert_eq!(reader.search(q, false, 0, 50).unwrap().total, 1, "{q}");
    }
}
