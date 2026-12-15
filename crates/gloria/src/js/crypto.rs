//! The native functions of `crypto.js`: the keys and the operations of `crypto.subtle`
//! (docs/browser-design.md, section 12, "`crypto.subtle`"). The algorithms are in `crate::crypto`.
//!
//! A `CryptoKey` object is a host object with a `Key`. The bytes of a key are only there. A function reads the
//! algorithm, the usages, and the `extractable` flag from the `Key`, never from an argument. `$.keyExport` gives the
//! bytes of a key to a script, and it needs the flag. `$.keyPack` gives them to the structured clone, and no script
//! gets them.

use super::digest::Algorithm as Hash;
use super::{arg, core, dom_err, string, R};
use crate::crypto::aes::{Aes, Invalid, BLOCK};
use crate::crypto::{ecdsa, kdf, mac, rsa};
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{JsResult, NativeFn, ObjId, PropKey, Value, Vm};

// The cost of the work in steps of the task. One step is about 5 ns in a release build (Apple M-series): the test
// `crypto::tests::times` prints the times.
/// A block of a hash: 64 bytes for SHA-1 and SHA-256, 128 bytes for SHA-384 and SHA-512.
const HASH_BLOCK: u64 = 80;
/// A block of 16 bytes of AES. CBC encrypts one block at a time.
const AES_BLOCK: u64 = 25;
const AES_CHAINED_BLOCK: u64 = 150;
const ECDSA_VERIFY: u64 = 100_000;
/// The steps of one part of PBKDF2, about 20 ms. `crypto.js` calculates the next part in a new task.
const DERIVE_PART: u64 = 4_000_000;

const NO_MEMORY: &str = "The page has no memory for the result";

/// The usages of a key in the order of the `usages` attribute. The bit of a usage is its place in the list.
const USAGES: [&str; 8] = ["encrypt", "decrypt", "sign", "verify", "deriveKey", "deriveBits", "wrapKey", "unwrapKey"];
const ENCRYPT: u32 = 1;
const DECRYPT: u32 = 1 << 1;
const SIGN: u32 = 1 << 2;
const VERIFY: u32 = 1 << 3;
const DERIVE: u32 = 1 << 4 | 1 << 5;
const WRAP: u32 = 1 << 6;
const UNWRAP: u32 = 1 << 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Name {
    AesCbc,
    AesCtr,
    AesGcm,
    AesKw,
    Hmac,
    Hkdf,
    Pbkdf2,
    RsaOaep,
    RsaPkcs1,
    RsaPss,
    Ecdsa,
}

/// The algorithms with the usages that a key can have. The key of an asymmetric algorithm is a public key.
const NAMES: [(Name, &str, u32); 11] = [
    (Name::AesCbc, "AES-CBC", ENCRYPT | DECRYPT | WRAP | UNWRAP),
    (Name::AesCtr, "AES-CTR", ENCRYPT | DECRYPT | WRAP | UNWRAP),
    (Name::AesGcm, "AES-GCM", ENCRYPT | DECRYPT | WRAP | UNWRAP),
    (Name::AesKw, "AES-KW", WRAP | UNWRAP),
    (Name::Hmac, "HMAC", SIGN | VERIFY),
    (Name::Hkdf, "HKDF", DERIVE),
    (Name::Pbkdf2, "PBKDF2", DERIVE),
    (Name::RsaOaep, "RSA-OAEP", ENCRYPT | WRAP),
    (Name::RsaPkcs1, "RSASSA-PKCS1-v1_5", VERIFY),
    (Name::RsaPss, "RSA-PSS", VERIFY),
    (Name::Ecdsa, "ECDSA", VERIFY),
];

impl Name {
    fn row(self) -> &'static (Name, &'static str, u32) {
        &NAMES[self as usize]
    }

    fn is_aes(self) -> bool {
        matches!(self, Name::AesCbc | Name::AesCtr | Name::AesGcm | Name::AesKw)
    }

    fn is_rsa(self) -> bool {
        matches!(self, Name::RsaOaep | Name::RsaPkcs1 | Name::RsaPss)
    }

    /// The key is an input of a key derivation function: it does not leave the page.
    fn derives(self) -> bool {
        matches!(self, Name::Hkdf | Name::Pbkdf2)
    }
}

#[derive(Clone)]
enum Material {
    /// A key of AES, HKDF, or PBKDF2.
    Secret(Vec<u8>),
    /// A key of HMAC. The number is the length in bits: the last byte can have bits that the key does not use.
    Mac(Hash, Vec<u8>, u32),
    Rsa(Hash, rsa::PublicKey),
    Ec(ecdsa::PublicKey),
}

/// The internal slots of a `CryptoKey`.
#[derive(Clone)]
pub(crate) struct Key {
    name: Name,
    extractable: bool,
    usages: u32,
    material: Material,
}

impl HostObject for Key {
    fn trace(&self, _: &mut Tracer) {}

    fn heap_size(&self) -> usize {
        std::mem::size_of::<Key>()
            + match &self.material {
                Material::Secret(bytes) | Material::Mac(_, bytes, _) => bytes.capacity(),
                Material::Rsa(_, key) => key.n.capacity() + key.e.capacity(),
                Material::Ec(_) => 0,
            }
    }
}

/// A run of PBKDF2 that is not at its end.
struct Derivation {
    run: kdf::Pbkdf2,
    /// The steps of one iteration.
    cost: u64,
}

impl HostObject for Derivation {
    fn trace(&self, _: &mut Tracer) {}

    fn heap_size(&self) -> usize {
        self.run.size()
    }
}

// ---- Arguments ----

fn name_arg(vm: &mut Vm, v: Value) -> JsResult<Name> {
    let text = string(vm, v)?;
    match NAMES.iter().find(|row| row.1 == text) {
        Some(row) => Ok(row.0),
        None => vm.type_err("not an algorithm"),
    }
}

fn hash_arg(vm: &mut Vm, v: Value) -> JsResult<Hash> {
    let text = string(vm, v)?;
    match Hash::from_name(&text) {
        Some(hash) => Ok(hash),
        None => vm.type_err("not a hash algorithm"),
    }
}

/// The bytes of a buffer. `undefined` has no bytes.
fn bytes(vm: &Vm, v: Value) -> Vec<u8> {
    vm.array_buffer_bytes(v).unwrap_or_default()
}

fn int(v: Value) -> Option<u32> {
    let n = v.as_int().map(f64::from).or(v.as_num())?;
    (n >= 0.0 && n <= f64::from(u32::MAX)).then_some(n as u32)
}

fn usage_bit(vm: &mut Vm, v: Value) -> JsResult<u32> {
    let text = string(vm, v)?;
    match USAGES.iter().position(|u| *u == text) {
        Some(i) => Ok(1 << i),
        None => vm.type_err("not a usage"),
    }
}

/// The key for an operation. The algorithm of the operation must be the algorithm of the key, and the key must
/// have the usage.
fn key_for(vm: &mut Vm, usage: Value, name: Value, key: Value) -> JsResult<(u32, Key)> {
    let usage = usage_bit(vm, usage)?;
    let name = name_arg(vm, name)?;
    // A key of HMAC, HKDF, or PBKDF2 can be long, and the copy below has its bytes.
    let size = vm.host_data::<Key>(key).map_or(0, |k| k.heap_size());
    vm.tick(size as u64 / super::BYTES_PER_STEP + 1)?;
    let Some(key) = vm.host_data::<Key>(key) else { return vm.type_err("The key is not a CryptoKey") };
    if key.name != name {
        return dom_err(vm, "InvalidAccessError", "The key is not a key of this algorithm");
    }
    if key.usages & usage == 0 {
        return dom_err(vm, "InvalidAccessError", "The key does not have the usage of this operation");
    }
    let key = key.clone();
    Ok((usage, key))
}

fn operation_err<T>(vm: &mut Vm, message: &str) -> JsResult<T> {
    dom_err(vm, "OperationError", message)
}

fn data_err<T>(vm: &mut Vm, message: &str) -> JsResult<T> {
    dom_err(vm, "DataError", message)
}

fn buffer(vm: &mut Vm, bytes: &[u8]) -> R {
    vm.heap_room(bytes.len(), NO_MEMORY)?;
    vm.new_array_buffer(bytes).map(Value::obj)
}

/// The steps of a hash of `len` bytes, with the padding.
pub(super) fn hash_steps(hash: Hash, len: usize) -> u64 {
    (len as u64 / hash.block_len() as u64 + 2) * HASH_BLOCK
}

/// The steps of one operation with a public key of RSA: about one multiplication for each bit of the exponent, and
/// the setup of the modulus.
fn rsa_steps(key: &rsa::PublicKey) -> u64 {
    let limbs = (key.n.len() as u64).div_ceil(8);
    (key.e.len() as u64 * 16 + 16) * limbs * limbs / 2 + 1
}

// ---- Keys ----

fn wrap_key(vm: &mut Vm, key: Key) -> Value {
    let proto = vm.realm.object_proto;
    // `crypto.js` sets the prototype of the interface.
    Value::obj(vm.new_host_object(proto, Box::new(key)))
}

/// The key of HMAC from its bytes (`HMAC`, "Import Key"): `length` is the number of bits that the key uses.
fn mac_key(vm: &mut Vm, hash: Hash, mut bytes: Vec<u8>, length: Option<u32>) -> JsResult<Material> {
    let Some(bits) = bytes.len().checked_mul(8).and_then(|b| u32::try_from(b).ok()).filter(|b| *b != 0) else {
        return data_err(vm, "The key has no bytes, or it is too long");
    };
    let length = length.unwrap_or(bits);
    if length > bits || length <= bits - 8 {
        return data_err(vm, "The length is not the length of the key");
    }
    clear_unused(&mut bytes, length);
    Ok(Material::Mac(hash, bytes, length))
}

/// Sets the bits after the first `length` bits to 0.
fn clear_unused(bytes: &mut [u8], length: u32) {
    if let (Some(last), rest @ 1..) = (bytes.last_mut(), length % 8) {
        *last &= 0xFF << (8 - rest);
    }
}

/// The value of a base64url text without padding (RFC 7515, section 2).
fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    if !text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    crate::net::http::forgiving_base64_decode(&text.replace('-', "+").replace('_', "/"))
}

fn base64url_encode(bytes: &[u8]) -> String {
    crate::net::http::base64_encode(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// The `alg` member of a JSON Web Key for a key.
fn jwk_algorithm(name: Name, material: &Material) -> Option<String> {
    let bits = |hash: Hash| hash.output_len() * 8;
    match (name, material) {
        (Name::AesCbc, Material::Secret(k)) => Some(format!("A{}CBC", k.len() * 8)),
        (Name::AesCtr, Material::Secret(k)) => Some(format!("A{}CTR", k.len() * 8)),
        (Name::AesGcm, Material::Secret(k)) => Some(format!("A{}GCM", k.len() * 8)),
        (Name::AesKw, Material::Secret(k)) => Some(format!("A{}KW", k.len() * 8)),
        (_, Material::Mac(Hash::Sha1, ..)) => Some("HS1".to_string()),
        (_, Material::Mac(hash, ..)) => Some(format!("HS{}", bits(*hash))),
        (Name::RsaOaep, Material::Rsa(Hash::Sha1, _)) => Some("RSA-OAEP".to_string()),
        (Name::RsaOaep, Material::Rsa(hash, _)) => Some(format!("RSA-OAEP-{}", bits(*hash))),
        (Name::RsaPkcs1, Material::Rsa(Hash::Sha1, _)) => Some("RS1".to_string()),
        (Name::RsaPkcs1, Material::Rsa(hash, _)) => Some(format!("RS{}", bits(*hash))),
        (Name::RsaPss, Material::Rsa(Hash::Sha1, _)) => Some("PS1".to_string()),
        (Name::RsaPss, Material::Rsa(hash, _)) => Some(format!("PS{}", bits(*hash))),
        _ => None,
    }
}

/// The members of a JSON Web Key that `crypto.js` read: an array with the order of this structure. A member that
/// is absent is `undefined`.
struct Jwk {
    kty: Option<String>,
    k: Option<String>,
    n: Option<String>,
    e: Option<String>,
    crv: Option<String>,
    x: Option<String>,
    y: Option<String>,
    d: Option<String>,
    alg: Option<String>,
    purpose: Option<String>,
    /// The bits of `key_ops`. `null` means that the list has an operation two times.
    ops: Value,
    ext: Value,
}

fn jwk_arg(vm: &mut Vm, v: Value) -> JsResult<Jwk> {
    let Some(list) = v.as_obj() else { return vm.type_err("not a JSON Web Key") };
    let mut fields = Vec::new();
    for i in 0..12 {
        let key: PropKey = vm.key_from_f64(f64::from(i));
        fields.push(vm.get(list, key, v)?);
    }
    let mut texts = Vec::new();
    for v in &fields[..10] {
        let text = if v.is_undefined() { None } else { Some(string(vm, *v)?) };
        // The copies of a text and its base64url decoding need about one step for each byte.
        vm.tick(text.as_ref().map_or(0, String::len) as u64)?;
        texts.push(text);
    }
    let mut texts = texts.into_iter();
    let mut next = || texts.next().flatten();
    Ok(Jwk { kty: next(), k: next(), n: next(), e: next(), crv: next(), x: next(), y: next(), d: next(), alg: next(), purpose: next(), ops: fields[10], ext: fields[11] })
}

/// A secret key has a usage. The standard makes this check after each other check of an import and of a generation.
fn need_usage(vm: &mut Vm, name: Name, usages: u32) -> JsResult<()> {
    if usages == 0 {
        return dom_err(vm, "SyntaxError", &format!("A key of {} needs a usage", name.row().1));
    }
    Ok(())
}

/// `$.keyImport(format, name, hash, extractable, usages, length, data)`: a new key. `data` is a buffer, or the list
/// of `Jwk` for the format `jwk`. `usages` is the number with the bits of the usages.
fn key_import(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let format = string(vm, arg(args, 0))?;
    let name = name_arg(vm, arg(args, 1))?;
    let extractable = vm.to_boolean(arg(args, 3));
    let usages = int(arg(args, 4)).unwrap_or(0);
    let length = int(arg(args, 5));
    let secret = !name.is_rsa() && name != Name::Ecdsa;
    let supported = match format.as_str() {
        "raw" => !name.is_rsa(),
        "jwk" => !name.derives(),
        "spki" => !secret,
        _ => false,
    };
    if !supported {
        return dom_err(vm, "NotSupportedError", &format!("The format {format} is not supported for a key of {}", name.row().1));
    }
    let jwk = if format == "jwk" { Some(jwk_arg(vm, arg(args, 6))?) } else { None };
    if !secret && jwk.as_ref().is_some_and(|j| j.d.is_some()) {
        return dom_err(vm, "NotSupportedError", "The private keys of asymmetric algorithms are not supported");
    }
    if usages & !name.row().2 != 0 {
        return dom_err(vm, "SyntaxError", &format!("A key of {} cannot have these usages", name.row().1));
    }
    if name.derives() && extractable {
        return dom_err(vm, "SyntaxError", "A key for a derivation is not extractable");
    }
    let hash = match name {
        Name::Hmac | Name::RsaOaep | Name::RsaPkcs1 | Name::RsaPss => Some(hash_arg(vm, arg(args, 2))?),
        _ => None,
    };
    let data = bytes(vm, arg(args, 6));
    vm.tick(data.len() as u64 / super::BYTES_PER_STEP + 1)?;
    let part = |text: &Option<String>| text.as_deref().and_then(base64url_decode);
    // RFC 7518, section 2: a number has the smallest number of bytes.
    let number = |text: &Option<String>| part(text).filter(|b| b.first() != Some(&0));
    if let Some(j) = &jwk {
        let kty = if name.is_rsa() { "RSA" } else if secret { "oct" } else { "EC" };
        if j.kty.as_deref() != Some(kty) {
            return data_err(vm, &format!("The member kty of the key is not {kty}"));
        }
        let purpose = if name.row().2 & (SIGN | VERIFY) != 0 { "sig" } else { "enc" };
        if usages != 0 && j.purpose.as_deref().is_some_and(|p| p != purpose) {
            return data_err(vm, &format!("The member use of the key is not {purpose}"));
        }
        if !j.ops.is_undefined() && int(j.ops).is_none_or(|ops| usages & !ops != 0) {
            return data_err(vm, "The member key_ops of the key does not have the usages");
        }
        if extractable && j.ext == Value::FALSE {
            return data_err(vm, "The member ext of the key says that the key is not extractable");
        }
    }
    let raw = match &jwk {
        Some(j) if secret => part(&j.k),
        _ => Some(data),
    };
    let Some(raw) = raw else { return data_err(vm, "The member k of the key is not base64url") };
    let material = match name {
        Name::Hmac => mac_key(vm, hash.unwrap_or(Hash::Sha256), raw, length)?,
        Name::Hkdf | Name::Pbkdf2 => Material::Secret(raw),
        Name::AesCbc | Name::AesCtr | Name::AesGcm | Name::AesKw if matches!(raw.len(), 16 | 24 | 32) => Material::Secret(raw),
        Name::AesCbc | Name::AesCtr | Name::AesGcm | Name::AesKw => return data_err(vm, "A key of AES has 128, 192, or 256 bits"),
        Name::RsaOaep | Name::RsaPkcs1 | Name::RsaPss => {
            let key = match &jwk {
                Some(j) => number(&j.n).zip(number(&j.e)).and_then(|(n, e)| rsa::PublicKey::new(&n, &e)),
                None => rsa::PublicKey::from_spki(&raw),
            };
            let Some(key) = key else { return data_err(vm, "The data is not a public key of RSA with a size that is supported") };
            Material::Rsa(hash.unwrap_or(Hash::Sha256), key)
        }
        Name::Ecdsa => {
            vm.tick(ECDSA_VERIFY / 100)?;
            let key = match &jwk {
                Some(j) if j.crv.as_deref() == Some("P-256") && j.alg.as_deref().is_none_or(|a| a == "ES256") => part(&j.x).zip(part(&j.y)).and_then(|(x, y)| ecdsa::PublicKey::new(&x, &y)),
                Some(_) => None,
                None if format == "raw" => ecdsa::PublicKey::from_raw(&raw),
                None => ecdsa::PublicKey::from_spki(&raw),
            };
            let Some(key) = key else { return data_err(vm, "The data is not a public key of the curve P-256") };
            Material::Ec(key)
        }
    };
    let alg = jwk.and_then(|j| j.alg);
    if name != Name::Ecdsa && alg.is_some() && alg != jwk_algorithm(name, &material) {
        return data_err(vm, "The member alg of the key is not the algorithm");
    }
    if secret {
        need_usage(vm, name, usages)?;
    }
    Ok(wrap_key(vm, Key { name, extractable, usages, material }))
}

/// `$.keyGenerate(name, hash, extractable, usages, length)`: a new key with random bytes. `length` is the number of
/// bits; `undefined` is the block size of the hash.
fn key_generate(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let name = name_arg(vm, arg(args, 0))?;
    let hash = if name == Name::Hmac { Some(hash_arg(vm, arg(args, 1))?) } else { None };
    let extractable = vm.to_boolean(arg(args, 2));
    let usages = int(arg(args, 3)).unwrap_or(0);
    if usages & !name.row().2 != 0 {
        return dom_err(vm, "SyntaxError", &format!("A key of {} cannot have these usages", name.row().1));
    }
    let length = int(arg(args, 4)).unwrap_or(hash.map_or(0, |h| h.block_len() as u32 * 8));
    if length == 0 || (name.is_aes() && !matches!(length, 128 | 192 | 256)) {
        return operation_err(vm, "The length of the key is not valid");
    }
    need_usage(vm, name, usages)?;
    let size = length.div_ceil(8) as usize;
    vm.heap_room(size, "The page has no memory for the key")?;
    vm.tick(size as u64 / 8 + 1)?;
    let mut key = vec![0; size];
    match core(vm) {
        Some(c) => c.hosts.entropy.fill(&mut key),
        None => return vm.type_err("The page has no entropy now"),
    }
    clear_unused(&mut key, length);
    let material = match hash {
        Some(hash) => Material::Mac(hash, key, length),
        None => Material::Secret(key),
    };
    Ok(wrap_key(vm, Key { name, extractable, usages, material }))
}

/// `$.keyInfo(value)`: `null` if the value is not a `CryptoKey`, or `[type, extractable, usages, name, hash, length,
/// exponent]`. `usages` has the bits. The last three are `undefined` for an algorithm without them.
fn key_info(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(key) = vm.host_data::<Key>(arg(args, 0)) else { return Ok(Value::NULL) };
    let (extractable, usages, name) = (key.extractable, key.usages, key.name.row().1);
    let (kind, hash, length, exponent) = match &key.material {
        Material::Secret(k) if key.name.is_aes() => ("secret", None, Some(k.len() * 8), None),
        Material::Secret(_) => ("secret", None, None, None),
        Material::Mac(hash, _, bits) => ("secret", Some(*hash), Some(*bits as usize), None),
        Material::Rsa(hash, k) => ("public", Some(*hash), Some(k.bits()), Some(k.e.clone())),
        Material::Ec(_) => ("public", None, None, None),
    };
    let exponent = match exponent {
        Some(e) => Value::obj(vm.new_array_buffer(&e)?),
        None => Value::UNDEFINED,
    };
    let hash = hash.map_or(Value::UNDEFINED, |h| vm.str(h.name()));
    let length = length.map_or(Value::UNDEFINED, |n| Value::num(n as f64));
    let values = vec![vm.str(kind), Value::bool(extractable), Value::num(f64::from(usages)), vm.str(name), hash, length, exponent];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.keyCheck(usage, name, key)`: throws if the key does not have the algorithm and the usage.
fn key_check(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    key_for(vm, arg(args, 0), arg(args, 1), arg(args, 2))?;
    Ok(Value::UNDEFINED)
}

/// `$.keyExport(format, key)`: the bytes of the key, or the list `[kty, alg, first, second]` for the format `jwk`:
/// `k` of a secret key, `n` and `e`, or `x` and `y`.
fn key_export(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let format = string(vm, arg(args, 0))?;
    let Some(key) = vm.host_data::<Key>(arg(args, 1)) else { return vm.type_err("The key is not a CryptoKey") };
    if key.name.derives() {
        return dom_err(vm, "NotSupportedError", "A key for a derivation has no export");
    }
    if !key.extractable {
        return dom_err(vm, "InvalidAccessError", "The key is not extractable");
    }
    let key = key.clone();
    // The text of a JSON Web Key needs more work than a copy of the bytes.
    vm.tick(key.heap_size() as u64 / if format == "jwk" { 4 } else { super::BYTES_PER_STEP } + 1)?;
    match (format.as_str(), &key.material) {
        ("raw", Material::Secret(k) | Material::Mac(_, k, _)) => buffer(vm, k),
        ("raw", Material::Ec(k)) => buffer(vm, &k.to_raw()),
        ("spki", Material::Rsa(_, k)) => buffer(vm, &k.to_spki()),
        ("spki", Material::Ec(k)) => buffer(vm, &k.to_spki()),
        ("jwk", material) => {
            let (kty, first, second) = match material {
                Material::Secret(k) | Material::Mac(_, k, _) => ("oct", &k[..], None),
                Material::Rsa(_, k) => ("RSA", &k.n[..], Some(&k.e[..])),
                Material::Ec(k) => ("EC", &k.x[..], Some(&k.y[..])),
            };
            vm.check_str_len(first.len().div_ceil(3) * 4)?;
            let alg = jwk_algorithm(key.name, material).map_or(Value::UNDEFINED, |a| vm.str(&a));
            let second = second.map_or(Value::UNDEFINED, |s| vm.str(&base64url_encode(s)));
            let values = vec![vm.str(kty), alg, vm.str(&base64url_encode(first)), second];
            Ok(Value::obj(vm.new_array(values)))
        }
        _ => dom_err(vm, "NotSupportedError", &format!("The format {format} is not supported for a key of {}", key.name.row().1)),
    }
}

// ---- The structured clone ----

/// `$.keyClone(key)`: a new object with the same key, for a clone in one heap.
fn key_clone(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(key) = vm.host_data::<Key>(arg(args, 0)).cloned() else { return vm.type_err("The key is not a CryptoKey") };
    vm.heap_room(key.heap_size(), NO_MEMORY)?;
    vm.tick(key.heap_size() as u64 / super::BYTES_PER_STEP + 1)?;
    Ok(wrap_key(vm, key))
}

fn pack(key: &Key) -> Vec<u8> {
    let hash_code = |hash: &Hash| [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512].iter().position(|h| h == hash).unwrap_or(0) as u8;
    let mut out = vec![key.name as u8, u8::from(key.extractable), key.usages as u8];
    match &key.material {
        Material::Secret(k) => out.extend_from_slice(k),
        Material::Mac(hash, k, bits) => {
            out.push(hash_code(hash));
            out.extend_from_slice(&bits.to_be_bytes());
            out.extend_from_slice(k);
        }
        Material::Rsa(hash, k) => {
            out.push(hash_code(hash));
            out.push(k.e.len() as u8);
            out.extend_from_slice(&k.e);
            out.extend_from_slice(&k.n);
        }
        Material::Ec(k) => out.extend_from_slice(&k.to_raw()),
    }
    out
}

/// The key of the bytes of `pack`. Each check of an import is here too: the bytes come from another heap.
fn unpack(data: &[u8]) -> Option<Key> {
    let hash_of = |code: u8| [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512].get(usize::from(code)).copied();
    let [name, extractable @ 0..=1, usages, rest @ ..] = data else { return None };
    let (name, _, allowed) = *NAMES.get(usize::from(*name))?;
    let usages = u32::from(*usages);
    let material = match name {
        Name::AesCbc | Name::AesCtr | Name::AesGcm | Name::AesKw if !matches!(rest.len(), 16 | 24 | 32) => return None,
        Name::AesCbc | Name::AesCtr | Name::AesGcm | Name::AesKw | Name::Hkdf | Name::Pbkdf2 => Material::Secret(rest.to_vec()),
        Name::Hmac => {
            let (head, k) = rest.split_first_chunk::<5>()?;
            let bits = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
            if bits == 0 || bits.div_ceil(8) as usize != k.len() {
                return None;
            }
            Material::Mac(hash_of(head[0])?, k.to_vec(), bits)
        }
        Name::RsaOaep | Name::RsaPkcs1 | Name::RsaPss => {
            let [hash, len, rest @ ..] = rest else { return None };
            let (e, n) = rest.split_at_checked(usize::from(*len))?;
            Material::Rsa(hash_of(*hash)?, rsa::PublicKey::new(n, e)?)
        }
        Name::Ecdsa => Material::Ec(ecdsa::PublicKey::from_raw(rest)?),
    };
    (usages & !allowed == 0).then_some(Key { name, extractable: *extractable == 1, usages, material })
}

/// `$.keyPack(key)`: a buffer with the key for a message to another heap. No script gets the buffer.
fn key_pack(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(out) = vm.host_data::<Key>(arg(args, 0)).map(pack) else { return vm.type_err("The key is not a CryptoKey") };
    vm.tick(out.len() as u64 / super::BYTES_PER_STEP + 1)?;
    buffer(vm, &out)
}

/// `$.keyUnpack(buffer)`: the key of a buffer of `$.keyPack`.
fn key_unpack(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let data = bytes(vm, arg(args, 0));
    vm.tick(data.len() as u64 / super::BYTES_PER_STEP + 1)?;
    match unpack(&data) {
        Some(key) => Ok(wrap_key(vm, key)),
        None => vm.type_err("The data of a clone is not valid"),
    }
}

// ---- Operations ----

fn block(vm: &mut Vm, v: Value, what: &str) -> JsResult<[u8; BLOCK]> {
    match bytes(vm, v).try_into() {
        Ok(b) => Ok(b),
        Err(_) => operation_err(vm, &format!("The {what} does not have 16 bytes")),
    }
}

/// `$.cipher(usage, name, key, data, ...parameters)`: the operations encrypt, decrypt, wrapKey, and unwrapKey.
/// The parameters: AES-CBC has the IV. AES-CTR has the counter and its length in bits. AES-GCM has the IV, the
/// additional data, and the length of the tag in bits. RSA-OAEP has the label.
fn cipher(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (usage, key) = key_for(vm, arg(args, 0), arg(args, 1), arg(args, 2))?;
    let forward = usage & (ENCRYPT | WRAP) != 0;
    if usage & (ENCRYPT | DECRYPT | WRAP | UNWRAP) == 0 {
        return vm.type_err("not a usage of a cipher");
    }
    let data = bytes(vm, arg(args, 3));
    // The result has at most two blocks more than the data.
    vm.heap_room(data.len() + 2 * BLOCK, NO_MEMORY)?;
    let blocks = (data.len() / BLOCK) as u64 + 8;
    let chained = key.name == Name::AesKw || (key.name == Name::AesCbc && forward);
    // The key wrap works on each half block six times.
    let rounds = if key.name == Name::AesKw { 12 } else { 1 };
    vm.tick(blocks * rounds * if chained { AES_CHAINED_BLOCK } else { AES_BLOCK })?;
    let aes = match &key.material {
        Material::Secret(k) => Aes::new(k),
        _ => None,
    };
    let out = match (key.name, aes) {
        (Name::AesCbc, Some(aes)) => {
            let iv = block(vm, arg(args, 4), "initialization vector")?;
            if forward { Ok(aes.cbc_encrypt(&iv, &data)) } else { aes.cbc_decrypt(&iv, &data) }
        }
        (Name::AesCtr, Some(aes)) => {
            let counter = block(vm, arg(args, 4), "counter")?;
            let Some(bits @ 1..=128) = int(arg(args, 5)) else { return operation_err(vm, "The length of the counter is not 1 to 128 bits") };
            aes.ctr(&counter, bits, &data)
        }
        (Name::AesGcm, Some(aes)) => {
            let (iv, aad) = (bytes(vm, arg(args, 4)), bytes(vm, arg(args, 5)));
            let tag = int(arg(args, 6)).unwrap_or(128);
            if iv.is_empty() {
                return operation_err(vm, "The initialization vector has no bytes");
            }
            if !matches!(tag, 32 | 64 | 96 | 104 | 112 | 120 | 128) {
                return operation_err(vm, "The length of the tag is not valid");
            }
            vm.tick((iv.len() + aad.len()) as u64 / BLOCK as u64 * AES_BLOCK)?;
            let tag = tag as usize / 8;
            if forward { aes.gcm_encrypt(&iv, &aad, tag, &data) } else { aes.gcm_decrypt(&iv, &aad, tag, &data) }
        }
        (Name::AesKw, Some(aes)) => if forward { aes.wrap(&data) } else { aes.unwrap(&data) },
        (Name::RsaOaep, _) if forward => {
            let Material::Rsa(hash, k) = &key.material else { return vm.type_err("not a key of RSA") };
            let label = bytes(vm, arg(args, 4));
            vm.tick(rsa_steps(k) + hash_steps(*hash, label.len()) + hash_steps(*hash, k.n.len()) * 8)?;
            let mut seed = vec![0; hash.output_len()];
            match core(vm) {
                Some(c) => c.hosts.entropy.fill(&mut seed),
                None => return vm.type_err("The page has no entropy now"),
            }
            k.oaep_encrypt(*hash, &label, &seed, &data).ok_or(Invalid)
        }
        _ => return dom_err(vm, "NotSupportedError", "The algorithm does not support the operation"),
    };
    match out {
        Ok(out) => buffer(vm, &out),
        Err(Invalid) => operation_err(vm, "The data is not valid for this operation"),
    }
}

/// `$.sign(name, key, data)`: the MAC of the data. Only HMAC has this operation.
fn sign(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let usage = vm.str("sign");
    let (_, key) = key_for(vm, usage, arg(args, 0), arg(args, 1))?;
    let Material::Mac(hash, k, _) = &key.material else { return dom_err(vm, "NotSupportedError", "The algorithm does not support the operation") };
    let data = bytes(vm, arg(args, 2));
    vm.tick(hash_steps(*hash, k.len()) + hash_steps(*hash, data.len()))?;
    buffer(vm, &mac::hmac(*hash, k, &[&data]))
}

/// `$.verify(name, key, signature, data, parameter)`: true if the signature is the signature of the data. The
/// parameter is the length of the salt in bytes for RSA-PSS, and the hash for ECDSA.
fn verify(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let usage = vm.str("verify");
    let (_, key) = key_for(vm, usage, arg(args, 0), arg(args, 1))?;
    let (signature, data) = (bytes(vm, arg(args, 2)), bytes(vm, arg(args, 3)));
    let valid = match &key.material {
        Material::Mac(hash, k, _) => {
            vm.tick(hash_steps(*hash, k.len()) + hash_steps(*hash, data.len()))?;
            crate::crypto::equal(&mac::hmac(*hash, k, &[&data]), &signature)
        }
        Material::Rsa(hash, k) => {
            vm.tick(rsa_steps(k) + hash_steps(*hash, data.len()) + hash_steps(*hash, k.n.len()) * 8)?;
            if key.name == Name::RsaPss {
                let salt = int(arg(args, 4)).unwrap_or(0);
                k.verify_pss(*hash, salt as usize, &data, &signature)
            } else {
                k.verify_pkcs1(*hash, &data, &signature)
            }
        }
        Material::Ec(k) => {
            let hash = hash_arg(vm, arg(args, 4))?;
            vm.tick(ECDSA_VERIFY + hash_steps(hash, data.len()))?;
            k.verify(hash, &data, &signature)
        }
        Material::Secret(_) => return dom_err(vm, "NotSupportedError", "The algorithm does not support the operation"),
    };
    Ok(Value::bool(valid))
}

/// `$.derive(usage, name, key, hash, length, salt, parameter)`: `length` is the number of bits or `null`. The
/// parameter is the additional information of HKDF or the number of iterations of PBKDF2. The result is a buffer
/// for HKDF, and for PBKDF2 a state for `$.deriveStep`.
fn derive(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (_, key) = key_for(vm, arg(args, 0), arg(args, 1), arg(args, 2))?;
    let hash = hash_arg(vm, arg(args, 3))?;
    let Material::Secret(secret) = &key.material else { return vm.type_err("not a key for a derivation") };
    let Some(bits) = int(arg(args, 4)).filter(|b| b % 8 == 0) else { return operation_err(vm, "The length is not a multiple of 8 bits") };
    let len = bits as usize / 8;
    let salt = bytes(vm, arg(args, 5));
    vm.tick(hash_steps(hash, secret.len()) + hash_steps(hash, salt.len()))?;
    if key.name == Name::Hkdf {
        let info = bytes(vm, arg(args, 6));
        let blocks = len.div_ceil(hash.output_len()).min(255) as u64;
        vm.tick(blocks * 2 * hash_steps(hash, info.len() + 64))?;
        return match kdf::hkdf(hash, secret, &salt, &info, len) {
            Some(out) => buffer(vm, &out),
            None => operation_err(vm, "HKDF cannot give a result of this length"),
        };
    }
    let Some(iterations @ 1..) = int(arg(args, 6)) else { return operation_err(vm, "The number of iterations is 0") };
    vm.heap_room(len, NO_MEMORY)?;
    let run = kdf::Pbkdf2::new(hash, secret, &salt, iterations, len);
    let proto = vm.realm.object_proto;
    Ok(Value::obj(vm.new_host_object(proto, Box::new(Derivation { run, cost: 2 * HASH_BLOCK }))))
}

/// `$.deriveStep(state)`: calculates the next part of PBKDF2. The result is `null` while the run is not at its end.
fn derive_step(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    // The steps count before the work: a task without steps does no work. A host can give a task fewer steps than a
    // part has.
    let part = match vm.step_limit() {
        0 => DERIVE_PART,
        limit => DERIVE_PART.min(limit / 2),
    };
    vm.tick(part / 100)?;
    let Some(state) = vm.host_data_mut::<Derivation>(arg(args, 0)) else { return vm.type_err("Illegal invocation") };
    let before = state.run.size();
    let done = state.run.run((part / state.cost).max(1) as u32);
    let (grown, steps) = (state.run.size() - before, u64::from(done) * state.cost);
    let out = state.run.result().map(<[u8]>::to_vec);
    vm.note_host_bytes(grown);
    vm.tick(steps)?;
    match out {
        Some(out) => buffer(vm, &out),
        None => Ok(Value::NULL),
    }
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, NativeFn)] = &[
        ("keyImport", 7, key_import),
        ("keyGenerate", 5, key_generate),
        ("keyInfo", 1, key_info),
        ("keyCheck", 3, key_check),
        ("keyExport", 2, key_export),
        ("keyClone", 1, key_clone),
        ("keyPack", 1, key_pack),
        ("keyUnpack", 1, key_unpack),
        ("cipher", 4, cipher),
        ("sign", 3, sign),
        ("verify", 5, verify),
        ("derive", 7, derive),
        ("deriveStep", 1, derive_step),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_of_the_names_has_the_order_of_the_names() {
        assert!(NAMES.iter().enumerate().all(|(i, row)| row.0 as usize == i));
    }

    #[test]
    fn a_key_goes_into_bytes_and_comes_back() {
        let mut point = vec![4];
        point.extend_from_slice(&crate::crypto::unhex("60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB67903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299"));
        for (name, usages, material) in [
            (Name::AesGcm, ENCRYPT, Material::Secret(vec![7; 16])),
            (Name::Pbkdf2, DERIVE, Material::Secret(vec![])),
            (Name::Hmac, SIGN, Material::Mac(Hash::Sha384, vec![7, 8], 11)),
            (Name::RsaPss, VERIFY, Material::Rsa(Hash::Sha512, rsa::PublicKey::new(&[0xFF; 128], &[1, 0, 1]).unwrap())),
            (Name::Ecdsa, VERIFY, Material::Ec(ecdsa::PublicKey::from_raw(&point).unwrap())),
        ] {
            let key = Key { name, extractable: name == Name::Hmac, usages, material };
            let data = pack(&key);
            assert_eq!(pack(&unpack(&data).unwrap()), data);
            // No bytes stop the reader, and no bytes give a usage that the algorithm does not have.
            for i in 0..data.len().min(16) {
                let _ = unpack(&data[..i]);
                for x in 0..=255 {
                    let mut bad = data.clone();
                    bad[i] = x;
                    if let Some(key) = unpack(&bad) {
                        assert_eq!(key.usages & !key.name.row().2, 0);
                    }
                }
            }
        }
    }

    #[test]
    fn base64url_has_no_other_letters() {
        assert_eq!(base64url_decode("-_8"), Some(vec![0xFB, 0xFF]));
        assert_eq!(base64url_encode(&[0xFB, 0xFF]), "-_8");
        assert_eq!(base64url_decode(""), Some(vec![]));
        for bad in ["+/8", "-_8=", "-_ 8", "a", "é"] {
            assert_eq!(base64url_decode(bad), None, "{bad}");
        }
    }
}
