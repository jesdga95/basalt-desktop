//! A chat-only connection. No Manager, device pairing, or engine lifecycle requests.
use super::*;
use basalt_common::util::api_origin;

pub(super) struct Api {
    origin: reqwest::Url,
    key: String,
}

impl Api {
    fn new(address: &str, key: &str) -> Result<Self> {
        let origin = api_origin(address).map_err(anyhow::Error::msg)?;
        ensure!(key.bytes().all(|b| b.is_ascii_graphic()), "The API key contains invalid characters.");
        Ok(Self { origin, key: key.into() })
    }

    pub(super) fn endpoint(&self) -> V {
        json!({"api":self.origin.scheme(),"host":self.origin.host_str().unwrap().trim_matches(['[', ']']),
            "port":self.origin.port_or_known_default(),"token":self.key})
    }

    pub(super) async fn models(&self, client: &reqwest::Client) -> Result<Vec<V>> {
        let mut request = client.get(self.origin.join("v1/models")?);
        if !self.key.is_empty() {
            request = request.bearer_auth(&self.key);
        }
        let mut response =
            request.timeout(Duration::from_secs(10)).send().await.context("Cannot reach the Basalt API")?;
        let status = response.status();
        ensure!(!matches!(status.as_u16(), 401 | 403), "Basalt refused the API key. Check the key and try again.");
        ensure!(status.is_success(), "The models endpoint returned {status}.");
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(bytes.len() + chunk.len() <= 4 * 1024 * 1024, "The model list is too large.");
            bytes.extend_from_slice(&chunk);
        }
        let reply: V = serde_json::from_slice(&bytes).context("Invalid response from /v1/models")?;
        let rows: Vec<_> = list(&reply["data"])
            .iter()
            .filter(|m| {
                let status = m["status"].as_str().or_else(|| m["status"]["value"].as_str());
                !text(&m["id"]).trim().is_empty() && status != Some("failed")
            })
            .cloned()
            .collect();
        ensure!(!rows.is_empty(), "No usable models at /v1/models. Check the server and its configuration.");
        Ok(rows)
    }
}

impl Host {
    pub(super) async fn add_api(&self, args: &V) -> Result<V> {
        let api = Api::new(text(&args[0]), text(&args[1]).trim())?;
        api.models(&transport::http().build()?).await?;
        let origin = api.origin.origin().ascii_serialization();
        let machine = json!({"kind":"api","name":api.origin.authority(),"origin":origin});
        self.store.lock().await.add_api(machine, &api.key)
    }

    pub(super) async fn direct_api(&self, id: &str) -> Result<Option<Api>> {
        let mut store = self.store.lock().await;
        let m = store.find(id)?;
        if m["kind"] != "api" {
            return Ok(None);
        }
        let origin = text(&m["origin"]).to_owned();
        Ok(Some(Api::new(&origin, &store.token(id)?)?))
    }

    // A CLI server can be restarted externally. Publish only changes, including recovery.
    pub(super) async fn watch_api(&self, id: &str) {
        let client = match transport::http().build() {
            Ok(client) => client,
            Err(e) => {
                let _ = push(&self.out, "api:models", json!({"id":id,"error":e.to_string()})).await;
                return;
            }
        };
        let mut last = V::Null;
        while !self.removing() {
            let result = match self.direct_api(id).await {
                Ok(Some(api)) => api.models(&client).await,
                Ok(None) => return,
                Err(e) => Err(e),
            };
            let event = match result {
                Ok(models) => json!({"id":id,"models":models}),
                Err(e) => json!({"id":id,"error":message(&e)}),
            };
            if event != last {
                if push(&self.out, "api:models", event.clone()).await.is_err() {
                    return;
                }
                last = event;
            }
            sleep(Duration::from_secs(5)).await;
        }
    }
}
