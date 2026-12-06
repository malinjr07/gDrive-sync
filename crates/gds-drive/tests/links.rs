//! PAIR-008 (docs/test-catalogue.md).
#![allow(missing_docs)]

use gds_drive::links::parse_folder_link;

#[test]
fn pair_008_folder_links() {
    let id = "1AbCdEfGhIjKlMnOpQrStUvWxYz_-12";
    for input in [
        format!("https://drive.google.com/drive/folders/{id}"),
        format!("https://drive.google.com/drive/u/1/folders/{id}?usp=sharing"),
        format!("https://drive.google.com/open?id={id}"),
        format!("  {id}  "),
    ] {
        assert_eq!(parse_folder_link(&input).as_deref(), Some(id), "{input}");
    }
    for bad in [
        "",
        "hello",
        "https://evil.com/folders/<script>",
        "short",
        "https://drive.google.com/drive/my-drive",
    ] {
        assert_eq!(parse_folder_link(bad), None, "{bad}");
    }
}
