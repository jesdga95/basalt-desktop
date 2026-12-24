use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use curve25519_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT as G,
    ristretto::{CompressedRistretto, RistrettoPoint},
    scalar::Scalar,
};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256, Sha512};
const LABEL: &str = "basalt-pair-v1";
struct Exchange {
    secret: Scalar,
    password: Scalar,
    message: [u8; 32],
}
impl Exchange {
    fn new(code: &str, secret: Scalar) -> Result<Self> {
        let code = code.replace([' ', '.', '-'], "").to_ascii_uppercase();
        ensure!(
            code.len() == 9 && code.chars().all(|c| "23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains(c)),
            "Check the nine-character pairing code."
        );
        let password = Scalar::from_bytes_mod_order_wide(&Sha512::digest(format!("{LABEL} w{code}")).into());
        let m = RistrettoPoint::from_uniform_bytes(&Sha512::digest(format!("{LABEL} M")).into());
        let message = (G * secret + m * password).compress().to_bytes();
        Ok(Self { secret, password, message })
    }
    fn finish(self, y: &[u8], fp: &[u8], proof: &[u8]) -> Result<Vec<u8>> {
        ensure!(fp.len() == 32, "Invalid certificate fingerprint.");
        let point = CompressedRistretto::from_slice(y)?.decompress().context("Invalid Manager response.")?;
        let n = RistrettoPoint::from_uniform_bytes(&Sha512::digest(format!("{LABEL} N")).into());
        let shared = (point - n * self.password) * self.secret;
        ensure!(shared != RistrettoPoint::default(), "Invalid pairing key.");
        let key = Sha512::new()
            .chain_update(format!("{LABEL} key"))
            .chain_update(self.message)
            .chain_update(y)
            .chain_update(shared.compress().as_bytes())
            .chain_update(self.password.as_bytes())
            .finalize();
        let mac = |role: &[u8]| {
            let mut m = Hmac::<Sha256>::new_from_slice(&key[..32]).expect("HMAC key");
            m.update(role);
            m.update(fp);
            m
        };
        mac(b"server").verify_slice(proof).map_err(|_| {
            anyhow::anyhow!("The pairing code or machine certificate did not match. Check the code on the machine.")
        })?;
        Ok(mac(b"client").finalize().into_bytes().to_vec())
    }
}
pub async fn lan(args: &V, name: &str) -> Result<V> {
    let exchange = Exchange::new(text(&args[2]), Scalar::from_bytes_mod_order_wide(&rand::random()))?;
    let host = text(&args[0]);
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    let mut ep = json!({"host":host,"port":args[1]});
    let first = Remote::new(ep.clone())?;
    let start = first.call("POST", "/m/v1/pair/start", &json!({"X":B64.encode(exchange.message),"name":name})).await?;
    let fp = first.fingerprint()?;
    let proof =
        exchange.finish(&B64.decode(text(&start["Y"]))?, &hex::decode(fp)?, &B64.decode(text(&start["confirm"]))?)?;
    ep["fingerprint"] = json!(fp);
    let pinned = Remote::new(ep.clone())?;
    let result = pinned
        .call("POST", "/m/v1/pair/finish", &json!({"session":start["session"],"confirm":B64.encode(proof)}))
        .await?;
    let hello = pinned.call("GET", "/m/v1/hello", &V::Null).await?;
    ep["name"] = hello["name"].clone();
    ep["kind"] = json!("lan");
    ep["device"] = result["device"].clone();
    ep["token"] = result["token"].clone();
    Ok(ep)
}
pub async fn discover() -> Result<V> {
    use mdns_sd::{ServiceDaemon, ServiceEvent};
    const KIND: &str = "_basalt-manager._tcp.local.";
    let daemon = ServiceDaemon::new()?;
    let rx = daemon.browse(KIND)?;
    let mut found = HashMap::new();
    let _=tokio::time::timeout(Duration::from_millis(2500),async{
        while let Ok(event)=rx.recv_async().await{
            let ServiceEvent::ServiceResolved(s)=event else{continue};
            let Some(fp)=s.get_property_val_str("fp")else{continue};
            let Some(host)=s.get_addresses().iter().map(|a|a.to_ip_addr()).filter(|ip|match ip{
                std::net::IpAddr::V4(ip)=>ip.is_private(),std::net::IpAddr::V6(ip)=>ip.is_unique_local()
            }).min_by_key(|ip|ip.is_ipv6())else{continue};
            let gpus=s.get_property_val_str("gpus").unwrap_or("").split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>();
            found.insert(fp.to_owned(),json!({"name":s.get_fullname().trim_end_matches(KIND).trim_end_matches('.'),"host":host.to_string(),"port":s.get_port(),"fingerprint":fp,"version":s.get_property_val_str("v").unwrap_or(""),"gpus":gpus}));
        }
    }).await;
    daemon.shutdown()?;
    let mut items: Vec<_> = found.into_values().collect();
    items.sort_by(|a, b| text(&a["name"]).cmp(text(&b["name"])));
    Ok(V::Array(items))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manager_vector_and_bad_confirmation() {
        let v: V = serde_json::from_str(include_str!("../../../manager/src/pair/vector.json")).unwrap();
        let bytes = |k: &str| hex::decode(text(&v[k])).unwrap();
        let exchange =
            || Exchange::new(text(&v["code"]), Scalar::from_bytes_mod_order(bytes("x").try_into().unwrap())).unwrap();
        assert_eq!(exchange().message.as_slice(), bytes("X"));
        assert_eq!(
            exchange().finish(&bytes("Y"), &bytes("fp"), &bytes("server_confirm")).unwrap(),
            bytes("client_confirm")
        );
        assert!(exchange().finish(&bytes("Y"), &[0; 32], &bytes("server_confirm")).is_err());
    }
}
