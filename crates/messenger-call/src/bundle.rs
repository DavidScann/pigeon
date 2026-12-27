//! The keys that go with a join. Media between two is encrypted by the connection itself, and these
//! are for a call that would come to run over a server of Meta's; a join without them is refused.

use messenger_signal::KeyPair;
use rand::{CryptoRng, RngCore};

use crate::thrift::{Struct, Value};

/// The keys of this device for one call, as the server takes them.
pub fn keys<R: RngCore + CryptoRng>(identity: &KeyPair, device: u32, rng: &mut R) -> Option<Vec<u8>> {
    let key = |pair: &KeyPair| Struct::new().with(2, Value::Binary(pair.public().serialize().to_vec())).with(3, Value::I32(1));
    let none = || Value::Binary(Vec::new());
    let no_text = || Value::Struct(Struct::new().with(2, Value::I64(0)).with(3, none()));
    let no_key = || Struct::new().with(2, none()).with(3, Value::I32(0));
    let (signed, once) = (KeyPair::generate(rng), KeyPair::generate(rng));
    let signature = identity.sign(&signed.public().serialize(), rng);
    // Room for keys of a second kind, which nobody sends.
    let second = Struct::new()
        .with(2, no_text())
        .with(3, none())
        .with(4, none())
        .with(5, Value::Struct(Struct::new().with(2, Value::Struct(no_key())).with(3, none())))
        .with(6, Value::Struct(no_key()));
    let bundle = Struct::new()
        .with(2, no_text())
        .with(3, none())
        .with(4, Value::Binary(identity.public().serialize().to_vec()))
        .with(5, Value::Struct(Struct::new().with(2, Value::Struct(key(&signed))).with(3, Value::Binary(signature.to_vec()))))
        .with(6, Value::Struct(key(&once)))
        .with(12, Value::Struct(second));
    let able = Struct::new().with(1, Value::I16(4)).with(2, Value::I16(7));
    let state = Struct::new()
        .with(1, Value::Binary(bundle.encode()))
        .with(2, Value::List(vec![Value::I16(2)]))
        .with(3, Value::Struct(Struct::new().with(1, Value::List(vec![Value::Struct(able)]))))
        .with(4, Value::Struct(Struct::new().with(1, Value::I16(0)).with(3, Value::Bool(true))))
        .with(5, Value::Struct(Struct::new().with(1, Value::I16(2))))
        .with(6, Value::I32(i32::try_from(device).ok()?))
        .with(7, Value::Map(Vec::new()))
        .with(8, Value::List(vec![Value::I32(0)]));
    Some(state.encode())
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_signal::{PublicKey, xeddsa};
    use rand::rngs::OsRng;

    #[test]
    fn the_identity_signs_the_key_of_the_call() {
        let identity = KeyPair::generate(&mut OsRng);
        let state = Struct::decode(&keys(&identity, 66, &mut OsRng).unwrap()).unwrap().0;
        assert_eq!(state.number(6), Some(66));
        let bundle = Struct::decode(state.bytes(1).unwrap()).unwrap().0;
        let named = PublicKey::deserialize(bundle.bytes(4).unwrap()).unwrap();
        assert_eq!(&named, identity.public());
        let signed = bundle.inner(5).unwrap();
        let key = signed.inner(2).unwrap().bytes(2).unwrap();
        assert!(xeddsa::verify(&named, key, signed.bytes(3).unwrap()).is_ok());
        assert_ne!(bundle.inner(6).unwrap().bytes(2), Some(key), "two keys");
    }

    #[test]
    fn it_is_as_long_as_the_one_that_was_taken() {
        // Seen on 2026-12-28: a state of 251 bytes with a bundle of 218, on device 66.
        let state = keys(&KeyPair::generate(&mut OsRng), 66, &mut OsRng).unwrap();
        assert_eq!((state.len(), Struct::decode(&state).unwrap().0.bytes(1).unwrap().len()), (251, 218));
    }
}
