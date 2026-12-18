use super::*;

const SOURCE: &[u8] = b"int main(void) { return 0; }\n";
const ISSUE: &[u8] = b"Review control only\n";

fn draft(control: bool) -> Draft {
    Draft {
        source: "regression.rs",
        bytes: b"fn main() {}\n".to_vec(),
        text: "Reviewed draft\n".to_owned(),
        control,
    }
}

fn packet_with(source: &[u8], issue: &[u8]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let proposed = root.path().join("proposed");
    fs::create_dir(&proposed).unwrap();
    fs::write(proposed.join("case.c"), source).unwrap();
    fs::write(proposed.join("issue.txt"), issue).unwrap();
    write_json(&root.path().join("packet.json"), &json!({
        "schema": 1,
        "status": "reproduced",
        "shareable_blake3": {"case.c": digest(source), "issue.txt": digest(issue)},
    })).unwrap();
    root
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn status_mapping_keeps_refusals_and_controls_out_of_reproduction() {
    assert_eq!(classify(&Err(unsupported("The format has no driver"))).status, "unsupported");
    assert_eq!(classify(&Err(unavailable(anyhow::anyhow!("The tool is absent")))).status, "unavailable");
    assert_eq!(classify(&Err(anyhow::anyhow!("Unexpected evidence"))).status, "unverified");
    assert_eq!(classify(&Ok(draft(false))).status, "reproduced");
    assert_eq!(classify(&Ok(draft(true))).status, "reproduced_control");

    let root = tempfile::tempdir().unwrap();
    assert!(shareable(&Ok(draft(true)), root.path()).unwrap().is_empty());
    assert!(!root.path().join("proposed").exists());
    let files = shareable(&Ok(draft(false)), root.path()).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(fs::read(root.path().join("proposed/regression.rs")).unwrap(), draft(false).bytes);
    assert_eq!(fs::read(root.path().join("proposed/issue.txt")).unwrap(), draft(false).text.as_bytes());
}

#[test]
fn review_binds_exact_source_and_blocks_unapproved_links() {
    let root = packet_with(SOURCE, ISSUE);
    let packet = root.path();
    let link = || Action::CompilerExplorer { packet: packet.to_owned() };
    assert!(run(link()).is_err());
    let (review, _) = review_files(packet).unwrap();
    assert!(run(Action::Approve { packet: packet.to_owned(), digest: review }).unwrap());
    let files = approved_files(packet).unwrap();
    let state = serde_json::to_vec(&json!({"sessions": [{"id": 1, "language": "c", "source": std::str::from_utf8(SOURCE).unwrap()}]})).unwrap();
    assert_eq!(explorer_link(&files).unwrap(), format!("https://godbolt.org/clientstate/{}", base64_url(&state)));
    assert_eq!(base64_url(b"abcd"), "YWJjZA");
    let shared = packet.join("shared");
    assert!(run(Action::Share { packet: packet.to_owned(), out: shared.clone() }).unwrap());
    assert_eq!(fs::read(shared.join("case.c")).unwrap(), SOURCE);
    assert!(!shared.join("packet.json").exists());
    fs::write(packet.join("proposed/case.c"), b"int main(void) { return 1; }\n").unwrap();
    assert!(run(link()).is_err());
}

#[test]
fn approval_refuses_a_changed_shareable_file() {
    let root = packet_with(SOURCE, ISSUE);
    let packet = root.path();
    let (review, _) = review_files(packet).unwrap();
    assert!(run(Action::Approve { packet: packet.to_owned(), digest: "not-the-digest".to_owned() }).is_err());
    assert!(run(Action::Approve { packet: packet.to_owned(), digest: review }).unwrap());
    fs::write(packet.join("proposed/issue.txt"), b"Changed text\n").unwrap();
    assert!(run(Action::Inspect { packet: packet.to_owned() }).is_err());
    assert!(run(Action::Share { packet: packet.to_owned(), out: packet.join("shared") }).is_err());
    assert!(!packet.join("shared").exists());
}

#[test]
fn local_sharing_copies_only_the_approved_bytes() {
    let root = packet_with(SOURCE, ISSUE);
    let packet = root.path();
    let (review, _) = review_files(packet).unwrap();
    assert!(run(Action::Approve { packet: packet.to_owned(), digest: review }).unwrap());
    let before = names(packet);
    assert!(run(Action::CompilerExplorer { packet: packet.to_owned() }).unwrap());
    assert_eq!(names(packet), before);
    let shared = packet.join("shared");
    assert!(run(Action::Share { packet: packet.to_owned(), out: shared.clone() }).unwrap());
    assert_eq!(names(&shared), ["case.c".to_owned(), "issue.txt".to_owned()]);
    assert_eq!(fs::read(shared.join("case.c")).unwrap(), SOURCE);
    assert_eq!(fs::read(shared.join("issue.txt")).unwrap(), ISSUE);
}
