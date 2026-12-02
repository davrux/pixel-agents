//! HTTP-41, HTTP-20: what this crate must never do. The routes the Electron client never calls
//! (browser flows, the guest page, zone push, the agent feed) and an `Accept: text/html` on a
//! data fetch (a gate miss would then answer 200 with the login page) must not appear in code.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn http_41_no_route_the_desktop_client_never_calls() {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.len() >= 10);
    let banned = [
        "\"/login",
        "\"/logout",
        "\"/register",
        "\"/feed",
        "/meet/",
        "\"/auth/oauth/start",
        "oauth/callback",
        "link/confirm",
        "zonePush",
        "zone-push",
        "text/html",
    ];
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        // code only: whole-line comments and everything after the test module marker are skipped
        let code = text.split("#[cfg(test)]").next().unwrap();
        for (n, line) in code.lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("//") {
                continue;
            }
            for b in banned {
                assert!(
                    !line.contains(b),
                    "{}:{}: `{b}` in `{}`",
                    f.display(),
                    n + 1,
                    line.trim()
                );
            }
        }
    }
}
