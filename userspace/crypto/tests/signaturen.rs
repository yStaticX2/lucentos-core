//! Signaturen, mit OpenSSL erzeugt, müssen sich prüfen lassen – und verfälschte nicht.

use lucent_crypto::der::ecdsa_sig;
use lucent_crypto::ec::Curve;
use lucent_crypto::rsa::{HashAlg, PublicKey};
use lucent_crypto::unhex;

const MSG: &[u8] = b"hallo lucent";
const EC256_PUB: &str = "044f43c42f911d6a4aec2e0d591ca321b5ee023773029384bd996a7ae8c1a567580c1b38a276bae57be1f575ebcbc314a33428397a0af1680b54db19af62276e74";
const EC256_SIG: &str = "3046022100850a580fc8294f5f8065c4b0755afde090ebbfba89db34a73fa3ef589786ee45022100a03a71dfcf1e373a2c0117cf167b7f92cb8038b1c1ebfd9e1fd3b0b448908a2f";
const EC384_PUB: &str = "048bff7cb72c34d93c10d055d84cc0da1b53aff8891021c768b8d7a2c07546a4feebf6b0453ea9fa7e41f8ac4ae478bedf9f2f3435425bf028b0341a8679e238a968cf082f43af663774ac3130b6dd44b670ce3a731c9b73f0e7e078719da59020";
const EC384_SIG: &str = "3065023100d3d1994e7f1c9f0765712fe4f149cd241c765814dc83bc8ad3ec3f06eb12cbf17f10cdaa3e0327eb7e7567b4604ab0f8023077c8f89c2eccc42f9326b7a606deb7df8c2c8adb78e4bbc15d51dadfed97480f7f107be099413432434c758a8cc7c265";
const RSA_N: &str = "E797E3D52626A145D3C4A797CD3D04358500273BCD4B478557D7B460EE8C8B949C212E18CE810EBB00D1E42AA2412E5271BB955F5E62506B2A591A7EC6772678EA083AE0067B45BDAE268BB5ED5B9A0AD26E8AEB581F48ECC09CAB3A56925D1715C733ED0EA633062DECE54D6AD49E51F47D525BB992294C411B724ACEA0836A77F98CD5B82A59C802BD809D875D67F70F7D07DAC96471EECF2B48FAD7E5AD6D885F97FFEF8BC69EBA39229BF77DBC54979C57F40C0CB2BB216B8BCDEC221148B269F53C2A2F70D73CB01A9C9E0107C8FF580D2E87B5D0EAA37FE471D8BA6B617411CD1E51DC3D858722A9F95984C096E7FDAC8A49BECBA3A07613F997F4E7FD";
const RSA1: &str = "a3791dc17db5ab82aa4260c4e06fedb2bb892fa47aee6c07bb5241233d6b31721b6dda77455adfedc9f83dcb0441832fcd7a12d7b15d5e575c25c9555cd359a8e63a38f3e3148e1a110eaf831447017fca221d4e6094bfc833df42004dc5b162b0d71587b2f06ef1062e89fb576ffdb25812b64c668a38beaf0c179827a06c3d8cc57178e69a1d1810d217e3b645adb2fd4de5511313df571442456b7afa4f78efe485248e1cf1c30203be6f541700f861658179bd60a2dcdf5e96b00431facb658382e18d63220abc6dd1ca4bc3b6017a20d736d3d17b242c2d6763cfdb7144aba69fd44c573dbf8ff194f8c17c9d432895e385e31921df1bc4647ec0e3a44e";
const RSAPSS: &str = "8b7c2a9f6f48dd7723387259e86ec0966219f13b4a38ab62e8867ffd231d0746079dee013e95228801d74e72dcf6f7851b367f058f88b32e82622288a7c9569758c9883bc2998b8d62b40a19002f2d4c9f3a53ae69d4074d80365954d709bfe26352cc2d49cbdcf2b4fea4e375abb8053c9629b2eaeb60cf71adbf04c277688c73323eef7f4160135d6e460705618ee8566c933731160733bd630cbf48eb50afa8ac15ee0d7aae0bd342ac6a69dfeb32aa3912872f7de5bc65dfafcb3aac59466d29910828717a3720b7ca5d6a252849340f73901b3cdf502b8db7a943bbd7ca509d1b04f9a086d982f53d8bb9c0f49d4be920ad3d0cf135d04cb0092e513b08";

#[test]
fn ecdsa() {
    for (c, key, sig, alg) in [(Curve::p256(), EC256_PUB, EC256_SIG, HashAlg::Sha256), (Curve::p384(), EC384_PUB, EC384_SIG, HashAlg::Sha384)] {
        let (r, s) = ecdsa_sig(&unhex(sig)).unwrap();
        let h = alg.digest(&[MSG]);
        assert!(c.verify(&unhex(key), &h, &r, &s), "{} gültig", c.name);
        let h2 = alg.digest(&[b"hallo lucenT"]);
        assert!(!c.verify(&unhex(key), &h2, &r, &s), "{} andere Nachricht", c.name);
    }
}

#[test]
fn rsa() {
    let k = PublicKey::new(&unhex(RSA_N), &[1, 0, 1]).unwrap();
    let h = HashAlg::Sha256.digest(&[MSG]);
    assert!(k.verify_pkcs1(HashAlg::Sha256, &h, &unhex(RSA1)));
    assert!(k.verify_pss(HashAlg::Sha256, &h, &unhex(RSAPSS)));
    let h2 = HashAlg::Sha256.digest(&[b"x"]);
    assert!(!k.verify_pkcs1(HashAlg::Sha256, &h2, &unhex(RSA1)));
    assert!(!k.verify_pss(HashAlg::Sha256, &h2, &unhex(RSAPSS)));
    assert!(!k.verify_pss(HashAlg::Sha256, &h, &unhex(RSA1)));
}
