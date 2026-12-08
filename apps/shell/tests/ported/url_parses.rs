//! The core's URL parser (rust/eo-core/src/ported/url_parse.rs, W8 LD-3) against `z.url()` —
//! WHATWG's parser on the trimmed value — recorded by
//! `apps/desktop/src/main/shell/ported.urlParses.test.ts`: every URL must be taken or refused as
//! the TypeScript took or refused it, the hosts UTS 46 decides among them.

use eo_shell::ported::url_parse::can_parse;

use super::common;

#[test]
fn the_core_takes_a_url_where_zod_does() {
    let cases = common::fixture("ported-url-parses.json");
    let cases = cases.as_array().expect("a list of URLs");
    assert!(cases.len() > 1000, "the recording holds every URL");
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            let url = case["url"].as_str().expect("a URL");
            let parses = case["parses"].as_bool().expect("an answer");
            let answer = can_parse(url);
            (answer != parses).then(|| format!("{url:?}: {answer}, not {parses}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
