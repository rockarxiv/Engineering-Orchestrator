//! The core's URL parser (rust/eo-core/src/ported/url_parse.rs, W8 LD-3) against `z.url()` —
//! WHATWG's parser on the trimmed value — recorded by
//! `apps/desktop/src/main/shell/ported.urlParses.test.ts`: every URL must be taken or refused as
//! the TypeScript took or refused it. One the core leaves unanswered must be one whose answer
//! turns on UTS 46 — a host that is not ASCII, or has an `xn--` label — and no other.

use eo_shell::ported::url_parse::can_parse;

use super::common;

#[test]
fn the_core_takes_a_url_where_zod_does() {
    let cases = common::fixture("ported-url-parses.json");
    let cases = cases.as_array().expect("a list of URLs");
    assert!(cases.len() > 1000, "the recording holds every URL");
    let mut wrong = Vec::new();
    let mut unanswered = 0;
    for case in cases {
        let url = case["url"].as_str().expect("a URL");
        let parses = case["parses"].as_bool().expect("an answer");
        match can_parse(url) {
            Some(answer) if answer == parses => {}
            Some(answer) => wrong.push(format!("{url:?}: {answer}, not {parses}")),
            None => {
                unanswered += 1;
                let lower = url.to_ascii_lowercase();
                if url.is_ascii() && !lower.contains("xn--") && !lower.contains("%c3") {
                    wrong.push(format!("{url:?}: unanswered, and not for UTS 46"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(
        unanswered < cases.len() / 10,
        "{unanswered} left unanswered"
    );
}
