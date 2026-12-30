//! Sets up encryption for connections to `wss://` servers.

/// Selects the code that rustls uses for encryption.
///
/// Call this before the first connection. Without it, rustls panics if the
/// enabled features of all dependencies don't add up to exactly one provider.
#[expect(
    deprecated,
    reason = "ring lacks post-quantum algorithms, but it needs fewer build tools than aws-lc-rs"
)]
pub fn install_crypto_provider() {
    // An error means that a provider is already set, and that one works too.
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_secure_connection_starts_without_a_panic() {
        install_crypto_provider();
        let (client, server) = tokio::io::duplex(1024);
        drop(server);

        let result =
            tokio_tungstenite::client_async_tls("wss://watch.example.com/ws", client).await;

        assert!(result.is_err(), "the other end is closed");
    }
}
