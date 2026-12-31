//! What the Worker calls.

use super::*;
use wasm_bindgen::prelude::*;

/// One question to the passkey. It stays in the memory of the Worker, and answering it
/// consumes it, whatever the answer is.
#[wasm_bindgen]
pub struct Challenge {
    webauthn: Webauthn,
    state: PasskeyAuthentication,
    options: String,
}

#[wasm_bindgen]
impl Challenge {
    /// `enrolled` is what the `enroll` program printed.
    #[wasm_bindgen(constructor)]
    pub fn new(origin: &str, enrolled: &str) -> Result<Challenge, JsError> {
        let webauthn = relying_party(&Url::parse(origin)?).map_err(told)?;
        let passkey: Passkey = serde_json::from_str(enrolled)?;
        let (options, state) = webauthn.start_passkey_authentication(&[passkey])?;
        Ok(Self {
            webauthn,
            state,
            options: serde_json::to_string(&options)?,
        })
    }

    pub fn options(&self) -> String {
        self.options.clone()
    }

    /// Seconds until the question is too old.
    pub fn lifetime(&self) -> u32 {
        CHALLENGE_SECONDS as u32
    }

    /// Check the answer. Returns the counter of the passkey, which is 0 if it has none.
    pub fn finish(self, response: &str) -> Result<u32, JsError> {
        let credential = serde_json::from_str(response)
            .map_err(|_| JsError::new("the passkey's answer has an unexpected form"))?;
        let result = verify(&self.webauthn, &credential, &self.state).map_err(told)?;
        Ok(result.counter())
    }
}

fn told(error: jdx_err::Report) -> JsError {
    JsError::new(&error.to_string())
}
