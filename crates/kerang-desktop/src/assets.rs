//! The embedded UI (`app/ui/`) served over the `kerang://` custom protocol.
//!
//! Files are compiled into the binary with `include_dir!`, so the app is a
//! single self-contained executable — no runtime asset path to get wrong.
//! Add a new asset by dropping it in `ui/`; [`mime_for`] covers html/css/js/svg/png.

use std::borrow::Cow;

use include_dir::{include_dir, Dir};
use wry::http::{header::CONTENT_TYPE, Request, Response};

static UI: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../ui");

fn mime_for(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".png") {
        "image/png"
    } else {
        "application/octet-stream"
    }
}

/// Handle one request for `kerang://localhost/<path>`.
pub fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let raw = request.uri().path();
    let path = match raw {
        "/" | "" => "index.html",
        other => other.trim_start_matches('/'),
    };

    match UI.get_file(path) {
        Some(file) => Response::builder()
            .header(CONTENT_TYPE, mime_for(path))
            .header("cache-control", "no-store")
            .body(Cow::Borrowed(file.contents()))
            .expect("static response"),
        None => Response::builder()
            .status(404)
            .header(CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Cow::Borrowed(&b"not found"[..]))
            .expect("404 response"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_index_and_assets() {
        let req = |p: &str| Request::builder().uri(p).body(Vec::new()).unwrap();

        let index = serve(&req("/"));
        assert_eq!(index.status(), 200);
        assert_eq!(index.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
        assert!(!index.body().is_empty());

        let css = serve(&req("/app.css"));
        assert_eq!(css.headers()[CONTENT_TYPE], "text/css; charset=utf-8");

        let js = serve(&req("/app.js"));
        assert_eq!(js.headers()[CONTENT_TYPE], "text/javascript; charset=utf-8");

        assert_eq!(serve(&req("/nope.txt")).status(), 404);
    }
}
