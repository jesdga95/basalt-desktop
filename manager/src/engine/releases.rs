//! Share one GitHub request across concurrent callers. Explicit refreshes skip the
//! ten-minute cache, and a failed request leaves the last good snapshot intact.
use super::source::Release;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const FRESH: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Cache(Mutex<Option<(Instant, Vec<Release>)>>);

impl Cache {
    pub async fn get(
        &self,
        refresh: bool,
        fetch: impl std::future::Future<Output = Result<Vec<Release>, String>>,
    ) -> Result<Vec<Release>, String> {
        let requested = Instant::now();
        let mut entry = self.0.lock().await;
        if let Some((at, list)) = entry.as_ref() {
            if *at > requested || (!refresh && at.elapsed() < FRESH) {
                return Ok(list.clone());
            }
        }
        let list = fetch.await?;
        *entry = Some((Instant::now(), list.clone()));
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn version(tag: &str) -> Result<Vec<Release>, String> {
        Ok(vec![Release {
            tag: tag.into(),
            date: String::new(),
            assets: vec![],
            pick: None,
            problems: vec![],
            notes: String::new(),
            unverified: false,
        }])
    }

    #[tokio::test]
    async fn only_manual_refresh_and_expiry_replace_a_good_list() {
        let cache = Cache::default();
        cache.get(false, version("v0.7.3")).await.unwrap();
        assert_eq!(cache.get(false, version("v0.8.0")).await.unwrap()[0].tag, "v0.7.3");
        assert_eq!(cache.get(true, version("v0.8.0")).await.unwrap()[0].tag, "v0.8.0");
        assert!(cache.get(true, async { Err("offline".into()) }).await.is_err());
        assert_eq!(cache.get(false, async { panic!("still fresh") }).await.unwrap()[0].tag, "v0.8.0");
        cache.0.lock().await.as_mut().unwrap().0 -= FRESH;
        assert_eq!(cache.get(false, version("v0.8.1")).await.unwrap()[0].tag, "v0.8.1");
    }

    #[tokio::test]
    async fn simultaneous_refreshes_share_one_fetch() {
        let cache = Cache::default();
        let (a, b) = tokio::join!(biased;
            cache.get(true, async { tokio::task::yield_now().await; version("new").await }),
            cache.get(true, async { panic!("duplicate request") })
        );
        assert_eq!(a.unwrap()[0].tag, b.unwrap()[0].tag);
    }

    #[tokio::test]
    #[ignore = "contacts the configured public GitHub release feed"]
    async fn refresh_from_github() {
        let dir = tempfile::tempdir().unwrap();
        let (url, _, device) = crate::api::tests::serve_for_test(dir.path()).await;
        let http = basalt_common::fetch::client();
        let get = |suffix: &str| http.get(format!("{url}/m/v1/engine/releases{suffix}")).bearer_auth(&device).send();
        let list: serde_json::Value =
            get("?refresh=true").await.unwrap().error_for_status().unwrap().json().await.unwrap();
        let cached: serde_json::Value = get("").await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(list, cached);
        assert!(!list[0]["assets"].as_array().unwrap().is_empty());
        eprintln!("Newest stable release {} for this machine {}", list[0]["tag"], list[0]["pick"]["name"]);
    }
}
