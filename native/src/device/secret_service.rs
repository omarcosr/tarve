//! `secureStore` on Linux: the Secret Service (`org.freedesktop.secrets`: GNOME Keyring, KWallet,
//! KeePassXC) over D-Bus. A sealed secret is an item of the default collection (the login
//! keyring), labelled "<alias> (Tarve secure store)", with the attributes `xdg:schema`
//! (`dev.tarve.SecureStore`), `file` (where the app keeps the sealed bytes), `alias` and `token`
//! (random, new for each seal). The sealed bytes the app keeps are only
//! `tarve-secret-service:1:<token>`, which no other machine's or account's keyring has an item
//! for; `open` finds the item by that token alone, so a moved or renamed home still opens it.
//!
//! A seal adds an item and leaves the earlier ones: once the app has the new sealed bytes in
//! place it asks to `keep` the item they name, which removes the file's others (after a failed
//! write it keeps the earlier one the file still names, so no secret is lost). A locked keyring,
//! or none yet, is unlocked or made through the service's own prompt, which ends when the user
//! answers it or the service leaves the bus. Secrets cross the session bus encrypted in
//! libsecret's session (`dh-ietf1024-sha256-aes128-cbc-pkcs7`), plain with a service that offers
//! none.
use super::secure::Failure;
use std::collections::HashMap;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zeroize::{Zeroize, Zeroizing};

const SERVICE: &str = "org.freedesktop.secrets";
const SCHEMA: &str = "dev.tarve.SecureStore";
const SEALED_PREFIX: &str = "tarve-secret-service:1:";
const CONTENT_TYPE: &str = "application/octet-stream";

/// A secret as the service carries it: session, parameters, value, content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// Runs `action` for the sealed file `file`: "seal" (`data` the secret; answers the sealed
/// bytes), "open" (`data` the sealed bytes; answers the secret), "keep" (`data` the sealed bytes
/// the file holds now, none when there is no file: the file's other items go) or "delete"
/// (`data` the file's sealed bytes, if any: the file's items and the one they name go).
pub(super) fn call(
    action: &str,
    alias: &str,
    file: &str,
    data: &[u8],
) -> Result<Option<Vec<u8>>, Failure> {
    async_io::block_on(async {
        let connection = crate::dbus::session().await.map_err(|error| {
            Failure::Unsupported(format!("no session bus for the Secret Service: {error}"))
        })?;
        let keyring = Keyring::connect(&connection).await?;
        match action {
            "seal" => keyring.seal(alias, file, data).await.map(Some),
            "open" => keyring.open(data).await.map(Some),
            "keep" => keyring.keep(file, data).await.map(|()| None),
            _ => keyring.delete(file, data).await.map(|()| None),
        }
    })
}

fn failed(what: &str) -> impl Fn(zbus::Error) -> Failure + '_ {
    move |error| Failure::Failed(format!("Secret Service: {what}: {error}"))
}

/// The bus has no `org.freedesktop.secrets` and none it can start.
fn service_unknown(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::MethodError(name, _, _) => {
            name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
        }
        zbus::Error::FDO(error) => matches!(**error, zbus::fdo::Error::ServiceUnknown(_)),
        _ => false,
    }
}

/// The service has no such session algorithm.
fn not_supported(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::MethodError(name, _, _) => {
            name.as_str() == "org.freedesktop.DBus.Error.NotSupported"
        }
        zbus::Error::FDO(error) => matches!(**error, zbus::fdo::Error::NotSupported(_)),
        _ => false,
    }
}

/// The token sealed bytes name.
fn token_of(sealed: &[u8]) -> Result<&str, Failure> {
    std::str::from_utf8(sealed)
        .ok()
        .and_then(|sealed| sealed.strip_prefix(SEALED_PREFIX))
        .filter(|token| !token.is_empty())
        .ok_or_else(|| Failure::Failed("the sealed data was not made by the Secret Service".into()))
}

/// How secrets cross the bus.
enum Session {
    Plain(OwnedObjectPath),
    /// AES-128-CBC under the key Diffie-Hellman agreed (`dh`), a random IV each secret.
    Encrypted {
        path: OwnedObjectPath,
        key: Zeroizing<[u8; 16]>,
    },
}

impl Session {
    fn path(&self) -> &OwnedObjectPath {
        match self {
            Self::Plain(path) | Self::Encrypted { path, .. } => path,
        }
    }

    fn wrap(&self, secret: &[u8]) -> Result<Secret, Failure> {
        Ok(match self {
            Self::Plain(path) => (
                path.clone(),
                Vec::new(),
                secret.to_vec(),
                CONTENT_TYPE.into(),
            ),
            Self::Encrypted { path, key } => {
                let iv = random::<16>()?;
                (
                    path.clone(),
                    iv.to_vec(),
                    dh::encrypt(key, &iv, secret),
                    CONTENT_TYPE.into(),
                )
            }
        })
    }

    fn unwrap(&self, secret: Secret) -> Result<Vec<u8>, Failure> {
        match self {
            Self::Plain(_) => Ok(secret.2),
            Self::Encrypted { key, .. } => dh::decrypt(key, &secret.1, &secret.2)
                .map_err(|error| Failure::Failed(format!("Secret Service: {error}"))),
        }
    }
}

struct Keyring<'c> {
    connection: &'c zbus::Connection,
    service: zbus::Proxy<'c>,
    session: Session,
}

impl<'c> Keyring<'c> {
    /// An encrypted session with the service, else a plain one; `Unsupported` when the bus has
    /// no service.
    async fn connect(connection: &'c zbus::Connection) -> Result<Self, Failure> {
        let service = zbus::Proxy::new(
            connection,
            SERVICE,
            "/org/freedesktop/secrets",
            "org.freedesktop.Secret.Service",
        )
        .await
        .map_err(failed("connecting"))?;
        let private = Zeroizing::new(random::<128>()?);
        let opened: Result<(OwnedValue, OwnedObjectPath), _> = service
            .call(
                "OpenSession",
                &(dh::ALGORITHM, Value::from(dh::public(&private[..]))),
            )
            .await;
        let session = match opened {
            Ok((peer, path)) => {
                let peer = Vec::<u8>::try_from(peer)
                    .map_err(|error| failed("opening a session")(error.into()))?;
                let key = dh::key(&private[..], &peer)
                    .map_err(|error| Failure::Failed(format!("Secret Service: {error}")))?;
                Session::Encrypted { path, key }
            }
            Err(error) if service_unknown(&error) => {
                return Err(Failure::Unsupported(
                    "no Secret Service on the session bus (GNOME Keyring, KWallet or KeePassXC)"
                        .into(),
                ));
            }
            Err(error) if not_supported(&error) => {
                let (_, path): (OwnedValue, OwnedObjectPath) = service
                    .call("OpenSession", &("plain", Value::from("")))
                    .await
                    .map_err(failed("opening a session"))?;
                Session::Plain(path)
            }
            Err(error) => return Err(failed("opening a session")(error)),
        };
        Ok(Self {
            connection,
            service,
            session,
        })
    }

    /// Runs the service's prompt at `path` ("/" when none is needed) and waits for the user, as
    /// long as the service is on the bus: what it completed with, or `Failed` when dismissed or
    /// the service left.
    async fn prompt(&self, path: &ObjectPath<'_>) -> Result<Option<OwnedValue>, Failure> {
        use futures_lite::StreamExt;
        if path.as_str() == "/" {
            return Ok(None);
        }
        let prompt = zbus::Proxy::new(
            self.connection,
            SERVICE,
            path.to_owned(),
            "org.freedesktop.Secret.Prompt",
        )
        .await
        .map_err(failed("prompting"))?;
        let mut completed = prompt
            .receive_signal("Completed")
            .await
            .map_err(failed("prompting"))?;
        let mut owners = zbus::fdo::DBusProxy::new(self.connection)
            .await
            .map_err(failed("prompting"))?
            .receive_name_owner_changed_with_args(&[(0, SERVICE)])
            .await
            .map_err(failed("prompting"))?;
        prompt
            .call::<_, _, ()>("Prompt", &("",))
            .await
            .map_err(failed("prompting"))?;
        let left = async {
            while let Some(change) = owners.next().await {
                if change
                    .args()
                    .is_ok_and(|change| change.new_owner().is_none())
                {
                    break;
                }
            }
            None
        };
        let message = futures_lite::future::or(completed.next(), left)
            .await
            .ok_or_else(|| {
                Failure::Failed(
                    "the Secret Service left the session bus before its prompt was answered".into(),
                )
            })?;
        let (dismissed, result): (bool, OwnedValue) =
            message.body().deserialize().map_err(failed("prompting"))?;
        if dismissed {
            return Err(Failure::Failed("the keyring prompt was dismissed".into()));
        }
        Ok(Some(result))
    }

    /// The default collection, unlocked; made (the service asks the user) when there is none.
    async fn collection(&self) -> Result<OwnedObjectPath, Failure> {
        let mut collection: OwnedObjectPath = self
            .service
            .call("ReadAlias", &("default",))
            .await
            .map_err(failed("finding the default keyring"))?;
        if collection.as_str() == "/" {
            let label: HashMap<&str, Value<'_>> = HashMap::from([(
                "org.freedesktop.Secret.Collection.Label",
                Value::from("Login"),
            )]);
            let (made, prompt): (OwnedObjectPath, OwnedObjectPath) = self
                .service
                .call("CreateCollection", &(label, "default"))
                .await
                .map_err(failed("making the default keyring"))?;
            collection = match self.prompt(&prompt).await? {
                Some(result) => OwnedObjectPath::try_from(result)
                    .map_err(|error| failed("making the default keyring")(error.into()))?,
                None => made,
            };
        }
        let locked: bool = zbus::Proxy::new(
            self.connection,
            SERVICE,
            collection.clone(),
            "org.freedesktop.Secret.Collection",
        )
        .await
        .map_err(failed("reading the keyring"))?
        .get_property("Locked")
        .await
        .map_err(failed("reading the keyring"))?;
        if locked {
            self.unlock(vec![collection.clone()]).await?;
        }
        Ok(collection)
    }

    async fn unlock(&self, objects: Vec<OwnedObjectPath>) -> Result<(), Failure> {
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = self
            .service
            .call("Unlock", &(objects,))
            .await
            .map_err(failed("unlocking the keyring"))?;
        self.prompt(&prompt).await.map(|_| ())
    }

    /// The items with these attributes, unlocked.
    async fn items(
        &self,
        attributes: &HashMap<&str, &str>,
    ) -> Result<Vec<OwnedObjectPath>, Failure> {
        let (mut unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self
            .service
            .call("SearchItems", &(attributes,))
            .await
            .map_err(failed("searching the keyring"))?;
        if !locked.is_empty() {
            self.unlock(locked.clone()).await?;
            unlocked.extend(locked);
        }
        Ok(unlocked)
    }

    async fn remove(&self, items: Vec<OwnedObjectPath>) -> Result<(), Failure> {
        for item in items {
            let prompt: OwnedObjectPath = zbus::Proxy::new(
                self.connection,
                SERVICE,
                item,
                "org.freedesktop.Secret.Item",
            )
            .await
            .map_err(failed("deleting a secret"))?
            .call("Delete", &())
            .await
            .map_err(failed("deleting a secret"))?;
            self.prompt(&prompt).await?;
        }
        Ok(())
    }

    /// A new item for `data`; the file's earlier ones stay until [`keep`](Self::keep).
    async fn seal(&self, alias: &str, file: &str, data: &[u8]) -> Result<Vec<u8>, Failure> {
        let collection = self.collection().await?;
        let token = hex(&random::<16>()?);
        let attributes = HashMap::from([
            ("xdg:schema", SCHEMA),
            ("file", file),
            ("alias", alias),
            ("token", token.as_str()),
        ]);
        let properties: HashMap<&str, Value<'_>> = HashMap::from([
            (
                "org.freedesktop.Secret.Item.Label",
                Value::from(format!("{alias} (Tarve secure store)")),
            ),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Value::from(attributes),
            ),
        ]);
        let mut item = (properties, self.session.wrap(data)?, false);
        let created: zbus::Result<(OwnedObjectPath, OwnedObjectPath)> = async {
            zbus::Proxy::new(
                self.connection,
                SERVICE,
                collection,
                "org.freedesktop.Secret.Collection",
            )
            .await?
            .call("CreateItem", &item)
            .await
        }
        .await;
        // A plain session's copy of the secret.
        item.1.2.zeroize();
        let (_, prompt) = created.map_err(failed("storing the secret"))?;
        self.prompt(&prompt).await?;
        Ok(format!("{SEALED_PREFIX}{token}").into_bytes())
    }

    async fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, Failure> {
        let token = token_of(sealed)?;
        let items = self
            .items(&HashMap::from([("xdg:schema", SCHEMA), ("token", token)]))
            .await?;
        let Some(item) = items.into_iter().next() else {
            return Err(Failure::Failed(
                "the keyring has no secret for this sealed data: it was sealed by another user or machine, or the keyring was reset".into(),
            ));
        };
        let mut secrets: HashMap<OwnedObjectPath, Secret> = self
            .service
            .call("GetSecrets", &(vec![item.clone()], self.session.path()))
            .await
            .map_err(failed("reading the secret"))?;
        let secret = secrets
            .remove(&item)
            .ok_or_else(|| Failure::Failed("Secret Service: the secret was not returned".into()))?;
        self.session.unwrap(secret)
    }

    /// Removes the file's items but the one `sealed` names (all of them when it is empty).
    async fn keep(&self, file: &str, sealed: &[u8]) -> Result<(), Failure> {
        let kept = if sealed.is_empty() {
            None
        } else {
            Some(token_of(sealed)?)
        };
        let mut stale = self
            .items(&HashMap::from([("xdg:schema", SCHEMA), ("file", file)]))
            .await?;
        if let Some(token) = kept {
            let named = self
                .items(&HashMap::from([
                    ("xdg:schema", SCHEMA),
                    ("file", file),
                    ("token", token),
                ]))
                .await?;
            stale.retain(|item| !named.contains(item));
        }
        self.remove(stale).await
    }

    /// Removes the file's items and the one `sealed` names, wherever its file was then.
    async fn delete(&self, file: &str, sealed: &[u8]) -> Result<(), Failure> {
        let mut items = self
            .items(&HashMap::from([("xdg:schema", SCHEMA), ("file", file)]))
            .await?;
        if let Ok(token) = token_of(sealed) {
            for item in self
                .items(&HashMap::from([("xdg:schema", SCHEMA), ("token", token)]))
                .await?
            {
                if !items.contains(&item) {
                    items.push(item);
                }
            }
        }
        self.remove(items).await
    }
}

/// `N` random bytes.
fn random<const N: usize>() -> Result<[u8; N], Failure> {
    use std::io::Read;
    let mut bytes = [0u8; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(|error| Failure::Failed(format!("no random bytes: {error}")))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// libsecret's `dh-ietf1024-sha256-aes128-cbc-pkcs7` session: Diffie-Hellman in RFC 2409's
/// second Oakley group (1024 bits, generator 2); the shared secret, left-padded to 128 bytes,
/// through HKDF-SHA256 (no salt, no info) to an AES-128 key; secrets in CBC mode with PKCS #7
/// padding, the IV their parameters.
mod dh {
    use num_bigint::BigUint;
    use sha2::{Digest, Sha256};
    use zeroize::Zeroizing;

    pub(super) const ALGORITHM: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";

    /// 2^1024 - 2^960 - 1 + 2^64 * (floor(2^894 pi) + 129093).
    const PRIME: &str = concat!(
        "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD1",
        "29024E088A67CC74020BBEA63B139B22514A08798E3404DD",
        "EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245",
        "E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED",
        "EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381",
        "FFFFFFFFFFFFFFFF",
    );

    fn prime() -> BigUint {
        BigUint::parse_bytes(PRIME.as_bytes(), 16).expect("the group's prime is hex")
    }

    /// The public key of `private` (big-endian bytes), as the service takes it.
    pub(super) fn public(private: &[u8]) -> Vec<u8> {
        BigUint::from(2u8)
            .modpow(&BigUint::from_bytes_be(private), &prime())
            .to_bytes_be()
    }

    /// The AES key `private` and the service's public key `peer` agree on.
    pub(super) fn key(private: &[u8], peer: &[u8]) -> Result<Zeroizing<[u8; 16]>, String> {
        let prime = prime();
        let one = BigUint::from(1u8);
        let peer = BigUint::from_bytes_be(peer);
        if peer <= one || peer >= &prime - &one {
            return Err("the service's public key is out of its group".into());
        }
        // The bytes are wiped; the BigUint copies of `private` and the shared secret are not, as
        // num-bigint has no zeroize.
        let shared = Zeroizing::new(
            peer.modpow(&BigUint::from_bytes_be(private), &prime)
                .to_bytes_be(),
        );
        let mut input = Zeroizing::new([0u8; 128]);
        input[128 - shared.len()..].copy_from_slice(&shared);
        // HKDF (RFC 5869): a zero salt extracts, one block of output is the key.
        let extracted = Zeroizing::new(hmac(&[0; 32], &[&input[..]]));
        let expanded = Zeroizing::new(hmac(&extracted[..], &[&[1]]));
        let mut key = Zeroizing::new([0u8; 16]);
        key.copy_from_slice(&expanded[..16]);
        Ok(key)
    }

    /// HMAC-SHA256 (RFC 2104) of `parts` in turn, under a key of at most one block.
    fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
        let mut block = [0u8; 64];
        block[..key.len()].copy_from_slice(key);
        let mut inner = Sha256::new();
        inner.update(block.map(|byte| byte ^ 0x36));
        for part in parts {
            inner.update(part);
        }
        let mut outer = Sha256::new();
        outer.update(block.map(|byte| byte ^ 0x5c));
        outer.update(inner.finalize());
        outer.finalize().into()
    }

    pub(super) fn encrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
        use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
        cbc::Encryptor::<aes::Aes128>::new(key.into(), iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(data)
    }

    pub(super) fn decrypt(key: &[u8; 16], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
        use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
        let iv: &[u8; 16] = iv
            .try_into()
            .map_err(|_| "a secret came without its 16-byte IV")?;
        cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
            .decrypt_padded_vec_mut::<Pkcs7>(data)
            .map_err(|_| "a secret did not decrypt with the session's key".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use zbus::object_server::SignalEmitter;

    const COLLECTION: &str = "/org/freedesktop/secrets/collection/login";
    const PROMPT: &str = "/org/freedesktop/secrets/prompt/1";

    fn bytes_of(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    }

    /// Against values Python's `cryptography` computed for the same keys (the prime checked
    /// against RFC 2409's formula there): the public key, the agreed AES key, and "hunter2"
    /// encrypted under the IV 0, 1, …, 15.
    #[test]
    fn the_session_key_and_secrets_are_libsecrets() {
        let private: Vec<u8> = (1..=128).collect();
        assert_eq!(
            dh::public(&private),
            bytes_of(
                "52893c96a07492593d36d00328ba21101c0ab104717cf1928b3890e1ecbd76e827e7ba7d589a03ef64f8f5648cea2b077409319013d832c41a04a3793eb4b73ca2a36306241de180ec36f5cfbef207ba2e04a39f1384dce12b8ebe27b54dbf049be0abc80ebd4849976974b2be955c2c87ba11712576887f5b96427a1d8fb2fd"
            )
        );
        let peer = bytes_of(
            "ca9b6aa791999ca005779d09efb14ca9ec6803b38955b4a4f1c66f2fcc6ca0876ae6158d920f765598226f3d15c985d12090a325f4e846e4e4b8e704f4134cebf6f696cb95ef323ed083841427d5f5cf2aeb33b9544f032a03f69902e5e55776f79d5c75d090f868b34504ac19d3c2d4700a7400f50c729944a06acb2b66063d",
        );
        let key = dh::key(&private, &peer).unwrap();
        assert_eq!(key.to_vec(), bytes_of("8c3d81503b8d3a1973d93ae7609b7d86"));
        let iv: [u8; 16] = std::array::from_fn(|at| at as u8);
        let sealed = dh::encrypt(&key, &iv, b"hunter2");
        assert_eq!(sealed, bytes_of("1660ef82565360fe4538cc9a94fc127c"));
        assert_eq!(dh::decrypt(&key, &iv, &sealed).unwrap(), b"hunter2");
        assert!(dh::decrypt(&[0; 16], &iv, &sealed).is_err());
        assert!(dh::decrypt(&key, &iv[..8], &sealed).is_err());
        assert!(dh::key(&private, &[1]).is_err());
    }

    /// What the fake's prompt does when called.
    #[derive(Clone, Copy, Default, PartialEq)]
    enum Answer {
        #[default]
        Unlock,
        Dismiss,
        /// Leaves the bus without completing.
        Leave,
    }

    #[derive(Default)]
    struct State {
        locked: bool,
        answer: Answer,
        /// Refuses the encrypted session, as a service with only "plain" does.
        plain_only: bool,
        key: Option<[u8; 16]>,
        items: Vec<(String, HashMap<String, String>, Vec<u8>)>,
        /// The secret values as they crossed the bus.
        carried: Vec<Vec<u8>>,
        next: u32,
        prompts: u32,
    }

    type Shared = Arc<Mutex<State>>;

    struct Service(Shared);
    struct Collection(Shared);
    struct Item(Shared, String);
    struct Prompt(Shared);

    fn path(text: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(text).unwrap()
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Service")]
    impl Service {
        fn open_session(
            &self,
            algorithm: String,
            input: OwnedValue,
        ) -> zbus::fdo::Result<(OwnedValue, OwnedObjectPath)> {
            let plain_only = self.0.lock().unwrap().plain_only;
            let session = path("/org/freedesktop/secrets/session/1");
            match algorithm.as_str() {
                "plain" => {
                    self.0.lock().unwrap().key = None;
                    Ok((OwnedValue::from(0u8), session))
                }
                dh::ALGORITHM if !plain_only => {
                    let private: Vec<u8> = (100..228).collect();
                    let peer = Vec::<u8>::try_from(input).unwrap();
                    self.0.lock().unwrap().key = Some(*dh::key(&private, &peer).unwrap());
                    let public = Value::from(dh::public(&private)).try_into().unwrap();
                    Ok((public, session))
                }
                _ => Err(zbus::fdo::Error::NotSupported(algorithm)),
            }
        }
        fn read_alias(&self, name: String) -> OwnedObjectPath {
            assert_eq!(name, "default");
            path(COLLECTION)
        }
        fn search_items(
            &self,
            attributes: HashMap<String, String>,
        ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
            let state = self.0.lock().unwrap();
            let found: Vec<OwnedObjectPath> = state
                .items
                .iter()
                .filter(|(_, item, _)| {
                    attributes
                        .iter()
                        .all(|(key, value)| item.get(key) == Some(value))
                })
                .map(|(at, _, _)| path(at))
                .collect();
            if state.locked {
                (Vec::new(), found)
            } else {
                (found, Vec::new())
            }
        }
        fn unlock(
            &self,
            _objects: Vec<OwnedObjectPath>,
        ) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
            (Vec::new(), path(PROMPT))
        }
        fn get_secrets(
            &self,
            items: Vec<OwnedObjectPath>,
            session: OwnedObjectPath,
        ) -> zbus::fdo::Result<HashMap<OwnedObjectPath, Secret>> {
            let (locked, key, stored) = {
                let state = self.0.lock().unwrap();
                (state.locked, state.key, state.items.clone())
            };
            if locked {
                return Err(zbus::fdo::Error::AccessDenied("locked".into()));
            }
            Ok(items
                .into_iter()
                .filter_map(|item| {
                    let (_, _, secret) = stored.iter().find(|(at, _, _)| at == item.as_str())?;
                    let (iv, value) = match key {
                        Some(key) => {
                            let iv = [7u8; 16];
                            (iv.to_vec(), dh::encrypt(&key, &iv, secret))
                        }
                        None => (Vec::new(), secret.clone()),
                    };
                    Some((item, (session.clone(), iv, value, CONTENT_TYPE.into())))
                })
                .collect())
        }
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Collection")]
    impl Collection {
        #[zbus(property)]
        fn locked(&self) -> bool {
            self.0.lock().unwrap().locked
        }
        async fn create_item(
            &self,
            properties: HashMap<String, OwnedValue>,
            secret: Secret,
            replace: bool,
            #[zbus(object_server)] server: &zbus::ObjectServer,
        ) -> zbus::fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
            assert!(!replace, "a seal leaves the earlier item until keep");
            let attributes: HashMap<String, String> =
                properties["org.freedesktop.Secret.Item.Attributes"]
                    .try_clone()
                    .unwrap()
                    .try_into()
                    .unwrap();
            let label: String = properties["org.freedesktop.Secret.Item.Label"]
                .try_clone()
                .unwrap()
                .try_into()
                .unwrap();
            assert_eq!(
                label,
                format!("{} (Tarve secure store)", attributes["alias"])
            );
            let at = {
                let mut state = self.0.lock().unwrap();
                if state.locked {
                    return Err(zbus::fdo::Error::AccessDenied("locked".into()));
                }
                let value = match state.key {
                    Some(key) => dh::decrypt(&key, &secret.1, &secret.2).unwrap(),
                    None => secret.2.clone(),
                };
                state.carried.push(secret.2);
                state.next += 1;
                let at = format!("{COLLECTION}/{}", state.next);
                state.items.push((at.clone(), attributes, value));
                at
            };
            server
                .at(at.as_str(), Item(self.0.clone(), at.clone()))
                .await?;
            Ok((path(&at), path("/")))
        }
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Item")]
    impl Item {
        fn delete(&self) -> OwnedObjectPath {
            self.0
                .lock()
                .unwrap()
                .items
                .retain(|(at, _, _)| *at != self.1);
            path("/")
        }
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
    impl Prompt {
        async fn prompt(
            &self,
            _window: String,
            #[zbus(connection)] connection: &zbus::Connection,
            #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        ) -> zbus::fdo::Result<()> {
            let answer = {
                let mut state = self.0.lock().unwrap();
                state.prompts += 1;
                if state.answer == Answer::Unlock {
                    state.locked = false;
                }
                state.answer
            };
            match answer {
                Answer::Unlock => {
                    Self::completed(&emitter, false, Value::from(vec![path(COLLECTION)])).await?;
                }
                Answer::Dismiss => {
                    Self::completed(&emitter, true, Value::from("")).await?;
                }
                Answer::Leave => {
                    connection.release_name(SERVICE).await?;
                }
            }
            Ok(())
        }
        #[zbus(signal)]
        async fn completed(
            emitter: &SignalEmitter<'_>,
            dismissed: bool,
            result: Value<'_>,
        ) -> zbus::Result<()>;
    }

    /// A real session bus (scripts/test-linux-session-bus.sh) with a fake Secret Service whose
    /// keyring starts locked: sealing unlocks it through its prompt, in an encrypted session;
    /// opening finds the secret by the sealed token wherever its file went; a new seal leaves the
    /// earlier item until `keep` names the one the file holds (after a failed write, the earlier
    /// one); delete removes them. A dismissed prompt, and a service that leaves the bus while its
    /// prompt waits, end the call with an error; a service with only plain sessions still works.
    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-session-bus.sh"]
    fn secrets_live_in_the_keyring_and_the_app_keeps_a_token() {
        crate::dbus::assert_private_bus();
        // Without a service the store says it has none.
        assert!(matches!(
            call("open", "a", "/f", b"tarve-secret-service:1:x"),
            Err(Failure::Unsupported(_))
        ));
        let state: Shared = Arc::new(Mutex::new(State {
            locked: true,
            ..Default::default()
        }));
        let service = async_io::block_on(async {
            zbus::connection::Builder::session()?
                .name(SERVICE)?
                .serve_at("/org/freedesktop/secrets", Service(state.clone()))?
                .serve_at(COLLECTION, Collection(state.clone()))?
                .serve_at(PROMPT, Prompt(state.clone()))?
                .build()
                .await
        })
        .expect("a fake Secret Service on the session bus");
        let items = || state.lock().unwrap().items.len();
        let file = "/home/ana/.config/app/secure-store/vault.sealed";
        let sealed = call("seal", "vault", file, b"hunter2").unwrap().unwrap();
        assert!(sealed.starts_with(SEALED_PREFIX.as_bytes()));
        assert!(!sealed.windows(7).any(|window| window == b"hunter2"));
        let (prompts, stored, encrypted, carried) = {
            let state = state.lock().unwrap();
            (
                state.prompts,
                state.items[0].2.clone(),
                state.key.is_some(),
                state.carried[0].clone(),
            )
        };
        assert_eq!(prompts, 1, "the locked keyring was unlocked");
        assert_eq!(stored, b"hunter2");
        assert!(encrypted, "an encrypted session");
        assert!(!carried.windows(7).any(|window| window == b"hunter2"));
        assert_eq!(
            call("open", "vault", file, &sealed).unwrap().unwrap(),
            b"hunter2"
        );
        // A new seal leaves the earlier secret openable until the file names the new one.
        let resealed = call("seal", "vault", file, b"correct horse")
            .unwrap()
            .unwrap();
        assert_ne!(resealed, sealed);
        assert_eq!(items(), 2);
        assert_eq!(
            call("open", "vault", file, &sealed).unwrap().unwrap(),
            b"hunter2"
        );
        assert_eq!(call("keep", "vault", file, &resealed).unwrap(), None);
        assert_eq!(items(), 1);
        assert!(matches!(
            call("open", "vault", file, &sealed),
            Err(Failure::Failed(_))
        ));
        // A seal whose file write failed: the file still names the earlier item, which stays.
        let unwritten = call("seal", "vault", file, b"lost").unwrap().unwrap();
        call("keep", "vault", file, &resealed).unwrap();
        assert_eq!(items(), 1);
        assert!(matches!(
            call("open", "vault", file, &unwritten),
            Err(Failure::Failed(_))
        ));
        // The token alone finds it: a moved home's file still opens.
        assert_eq!(
            call("open", "vault", "/home/moved/vault.sealed", &resealed)
                .unwrap()
                .unwrap(),
            b"correct horse"
        );
        // Another file's secret is another item; delete removes the file's and the one named.
        let other = call("seal", "vault", "/other.sealed", b"x")
            .unwrap()
            .unwrap();
        call("keep", "vault", "/other.sealed", &other).unwrap();
        assert_eq!(items(), 2);
        assert_eq!(call("delete", "vault", file, &resealed).unwrap(), None);
        assert_eq!(items(), 1);
        assert!(matches!(
            call("open", "vault", file, &resealed),
            Err(Failure::Failed(_))
        ));
        assert!(matches!(
            call("open", "vault", file, b"plain bytes"),
            Err(Failure::Failed(_))
        ));
        // A dismissed unlock prompt ends the seal with an error.
        {
            let mut state = state.lock().unwrap();
            state.locked = true;
            state.answer = Answer::Dismiss;
        }
        assert_eq!(
            call("seal", "vault", file, b"x"),
            Err(Failure::Failed("the keyring prompt was dismissed".into()))
        );
        // A service that leaves while its prompt waits ends it too, instead of waiting forever.
        state.lock().unwrap().answer = Answer::Leave;
        assert!(matches!(
            call("seal", "vault", file, b"x"),
            Err(Failure::Failed(message)) if message.contains("left the session bus")
        ));
        async_io::block_on(service.request_name(SERVICE)).unwrap();
        // A service with only plain sessions.
        {
            let mut state = state.lock().unwrap();
            state.answer = Answer::Unlock;
            state.plain_only = true;
        }
        let plain = call("seal", "vault", file, b"plain secret")
            .unwrap()
            .unwrap();
        assert_eq!(state.lock().unwrap().key, None);
        assert_eq!(
            call("open", "vault", file, &plain).unwrap().unwrap(),
            b"plain secret"
        );
        async_io::block_on(service.close()).unwrap();
    }
}
