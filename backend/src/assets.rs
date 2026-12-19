//! Static images baked into the binary: the favicon and the login-page stills.
//!
//! Embedding keeps the container read-only with nothing extra to mount, and
//! makes the set of public files exactly the list below.

use axum::{
    extract::Path,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};

const ASSETS: &[(&str, &str, &[u8])] = &[
    ("favicon.svg", "image/svg+xml", include_bytes!("../assets/favicon.svg")),
    ("favicon.png", "image/png", include_bytes!("../assets/favicon.png")),
    ("apple-touch-icon.png", "image/png", include_bytes!("../assets/apple-touch-icon.png")),
    ("hero.jpg", "image/jpeg", include_bytes!("../assets/stills/hero.jpg")),
    ("bride.jpg", "image/jpeg", include_bytes!("../assets/stills/bride.jpg")),
    ("bridesmaids.jpg", "image/jpeg", include_bytes!("../assets/stills/bridesmaids.jpg")),
    ("family.jpg", "image/jpeg", include_bytes!("../assets/stills/family.jpg")),
    ("car.jpg", "image/jpeg", include_bytes!("../assets/stills/car.jpg")),
];

fn serve(mime: &'static str, body: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=86400"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

pub async fn asset(Path(name): Path<String>) -> Response {
    match ASSETS.iter().find(|(n, _, _)| *n == name) {
        Some((_, mime, body)) => serve(mime, body),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Browsers ask for /favicon.ico whatever the page says.
pub async fn favicon_ico() -> Response {
    serve("image/png", ASSETS[1].2)
}
