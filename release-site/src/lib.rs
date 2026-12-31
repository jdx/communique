//! Checks passkeys for the release site. The Worker keeps the question and what it is
//! about, asks each one once, and decides what a confirmation covers.

use jdx_err::{Result, WrapErr, ensure, err};
use serde::Deserialize;
pub use webauthn_rs::prelude::*;

pub const CHALLENGE_SECONDS: u64 = 120;
pub const NAME: &str = "Release site";

pub fn relying_party(origin: &Url) -> Result<Webauthn> {
    let host = origin.host_str().unwrap_or_default();
    WebauthnBuilder::new(host, origin)
        .and_then(|builder| {
            builder
                .rp_name(NAME)
                .timeout(std::time::Duration::from_secs(CHALLENGE_SECONDS))
                .build()
        })
        .wrap_err("passkeys can't be used with this address")
}

pub fn verify(
    webauthn: &Webauthn,
    credential: &PublicKeyCredential,
    challenge: &PasskeyAuthentication,
) -> Result<AuthenticationResult> {
    require_own_page(credential.response.client_data_json.as_ref())?;
    let result = webauthn
        .finish_passkey_authentication(credential, challenge)
        .map_err(|e| err!("the passkey wasn't accepted ({e})"))?;
    ensure!(
        result.user_verified(),
        "the passkey didn't check who you are"
    );
    Ok(result)
}

pub fn register(
    webauthn: &Webauthn,
    credential: &RegisterPublicKeyCredential,
    challenge: &PasskeyRegistration,
) -> Result<Passkey> {
    require_own_page(credential.response.client_data_json.as_ref())?;
    webauthn
        .finish_passkey_registration(credential, challenge)
        .map_err(|e| err!("the passkey wasn't accepted ({e})"))
}

/// Refuse an answer that was given inside another site's page. `webauthn-rs` checks this
/// only when a passkey is added.
fn require_own_page(client_data: &[u8]) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ClientData {
        #[serde(default)]
        cross_origin: bool,
        top_origin: Option<serde_json::Value>,
    }
    let data: ClientData = serde_json::from_slice(client_data)
        .wrap_err("the passkey's answer has an unexpected form")?;
    ensure!(
        !data.cross_origin && data.top_origin.is_none(),
        "the passkey was used inside another site"
    );
    Ok(())
}

#[cfg(target_arch = "wasm32")]
mod worker;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_an_answer_from_inside_another_site() {
        assert!(require_own_page(br#"{"type":"webauthn.get"}"#).is_ok());
        assert!(require_own_page(br#"{"crossOrigin":false}"#).is_ok());
        assert!(require_own_page(br#"{"crossOrigin":true}"#).is_err());
        assert!(require_own_page(br#"{"topOrigin":"https://other.example"}"#).is_err());
        assert!(require_own_page(b"no json").is_err());
    }
}
