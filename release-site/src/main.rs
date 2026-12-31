//! Adds a passkey for a release site, on the operator's own computer. The site itself
//! never accepts a new passkey.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    jdx_err::Renderer::new().handle_exit(native::main())
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use communique_release_site::{
        CHALLENGE_SECONDS, NAME, Url, Uuid, Webauthn, register, relying_party,
    };
    use jdx_err::{Result, bail, err};
    use sha2::{Digest, Sha256};
    use std::io::IsTerminal;

    pub fn main() -> Result<()> {
        let mut arguments = std::env::args().skip(1);
        let (Some(origin), None) = (arguments.next(), arguments.next()) else {
            bail!("usage: enroll https://releases.example.org");
        };
        enroll(&origin)
    }

    /// The account of a passkey stays the same for an address, so that adding one again
    /// replaces it. It names the account, and is neither a secret nor the trusted key.
    fn account(origin: &str) -> Uuid {
        let hash = Sha256::digest(format!("communique/release-site/{origin}"));
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash[..16]);
        Uuid::from_bytes(bytes)
    }

    fn party(origin: &str) -> Result<(Url, Webauthn)> {
        let url = Url::parse(origin).map_err(|_| err!("{origin:?} isn't an address"))?;
        let secure = url.scheme() == "https"
            || (url.scheme() == "http" && url.host_str() == Some("localhost"));
        if !secure || url.origin().ascii_serialization() != origin {
            bail!("the address has to start with https:// and end after the host name");
        }
        let party = relying_party(&url)?;
        Ok((url, party))
    }

    fn enroll(origin: &str) -> Result<()> {
        let (url, party) = party(origin)?;
        let host = url.host_str().unwrap_or_default();
        let name = format!("{NAME} ({host})");
        let (options, state) =
            party.start_passkey_registration(account(origin), &name, NAME, None)?;
        let start = std::time::Instant::now();
        // A browser doesn't send what comes after the #.
        let fragment = form_urlencoded::Serializer::new(String::new())
            .append_pair("options", &serde_json::to_string(&options)?)
            .finish();
        eprintln!("Open this link within two minutes, on the device with the passkey:");
        eprintln!("{origin}/enroll#{fragment}");
        let answer = read_answer()?;
        if start.elapsed().as_secs() >= CHALLENGE_SECONDS {
            bail!("this took longer than two minutes. Start again");
        }
        // The error could quote something else that was pasted.
        let credential = serde_json::from_str(&answer)
            .map_err(|_| err!("this isn't the answer from the page. Start again"))?;
        let passkey = register(&party, &credential, &state)?;
        eprintln!("The passkey works for {origin}.");
        if std::io::stdout().is_terminal() {
            eprintln!("Save the whole next line as the Worker's secret PASSKEY.");
            eprintln!("It replaces the passkey that is there now.");
        }
        println!("{}", serde_json::to_string(&passkey)?);
        Ok(())
    }

    fn read_answer() -> Result<String> {
        if std::io::stdin().is_terminal() {
            // A terminal cuts long lines, on macOS after 1024 bytes. This doesn't.
            eprintln!("Then paste the answer from that page here. It stays hidden.");
            return Ok(rpassword::read_password()?);
        }
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        Ok(line)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn each_address_has_its_own_account() {
            let one = account("https://releases.example.org");
            assert_eq!(one, account("https://releases.example.org"));
            assert_ne!(one, account("https://other.example.org"));
        }

        #[test]
        fn only_takes_a_secure_address_without_a_path() {
            assert!(party("https://releases.example.org").is_ok());
            assert!(party("http://localhost:8787").is_ok());
            for wrong in [
                "http://releases.example.org",
                "https://releases.example.org/",
                "https://releases.example.org/path",
                "releases.example.org",
            ] {
                assert!(party(wrong).is_err(), "{wrong}");
            }
        }
    }
}
