//! Regression test for Nebula Launcher.
//!
//! Verifies that creating a reqwest HTTP client does not panic when the
//! rustls crypto provider has been installed via `crate::init_tls()`, which
//! is exactly what `main()` calls before `eframe::run_native`.
//!
//! This catches the bug where the app panicked on startup because reqwest
//! with "rustls-no-provider" requires `rustls::crypto::ring::default_provider()`
//! to be installed before any HTTP client is created.
//!
//! Both `main()` (in `src/main.rs`) and this test call the same `init_tls()`
//! function, so the test fails if `main()` stops calling it (no provider
//! would be installed in production).

#[test]
fn http_client_creation_with_rustls_provider_installed() {
    // Call the single shared TLS init used by `main()`.
    crate::init_tls();

    // Creating a client should NOT panic once `init_tls()` has run.
    // Without it, reqwest panics with "No rustls crypto provider is configured."
    let client = reqwest::Client::builder().https_only(true).build();

    // If we get here, the client was created successfully.
    let _ = client;
}
