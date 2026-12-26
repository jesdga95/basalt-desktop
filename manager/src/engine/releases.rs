//! Share one GitHub request across concurrent callers. Explicit refreshes skip the
//! ten-minute cache, and a failed request leaves the last good snapshot intact. Once GitHub
//! refuses because of its request limit, nobody asks it again before the time it named.
use super::source::{Release, Unread};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const FRESH: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Known {
    list: Option<(Instant, Vec<Release>)>,
    closed_until: Option<Instant>,
}
#[derive(Default)]
pub struct Cache(Mutex<Known>);

impl Cache {
    pub async fn get(
        &self,
        refresh: bool,
        fetch: impl std::future::Future<Output = Result<Vec<Release>, Unread>>,
    ) -> Result<Vec<Release>, Unread> {
        let requested = Instant::now();
        let mut known = self.0.lock().await;
        if let Some((at, list)) = &known.list {
            if *at > requested || (!refresh && at.elapsed() < FRESH) {
                return Ok(list.clone());
            }
        }
        let wait = known.closed_until.map(|at| at.saturating_duration_since(Instant::now())).filter(|w| !w.is_zero());
        let answer = match wait {
            Some(wait) => Err(Unread::Limited(wait)),
            None => fetch.await,
        };
        match answer {
            Ok(list) => {
                *known = Known { list: Some((Instant::now(), list.clone())), closed_until: None };
                Ok(list)
            }
            Err(Unread::Limited(wait)) => {
                known.closed_until = Some(Instant::now() + wait);
                match &known.list {
                    Some((_, list)) if !refresh => Ok(list.clone()),
                    _ => Err(Unread::Limited(wait)),
                }
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn version(tag: &str) -> Result<Vec<Release>, Unread> {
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
        assert!(cache.get(true, async { Err(Unread::Failed("offline".into())) }).await.is_err());
        assert_eq!(cache.get(false, async { panic!("still fresh") }).await.unwrap()[0].tag, "v0.8.0");
        cache.0.lock().await.list.as_mut().unwrap().0 -= FRESH;
        assert_eq!(cache.get(false, version("v0.8.1")).await.unwrap()[0].tag, "v0.8.1");
    }

    #[tokio::test]
    async fn after_githubs_limit_nobody_asks_before_the_time_it_named() {
        let cache = Cache::default();
        let refused = || async { Err(Unread::Limited(Duration::from_secs(900))) };
        let never = || async { panic!("asked again") };
        assert!(matches!(cache.get(false, refused()).await, Err(Unread::Limited(_))));
        for refresh in [false, true, false] {
            assert!(matches!(cache.get(refresh, never()).await, Err(Unread::Limited(_))));
        }
        let reopen = async || cache.0.lock().await.closed_until = Some(Instant::now());
        reopen().await;
        cache.get(false, version("v0.8.0")).await.unwrap();
        // an old list is better than none, but a refresh says that it could not
        cache.0.lock().await.list.as_mut().unwrap().0 -= FRESH;
        assert_eq!(cache.get(false, refused()).await.unwrap()[0].tag, "v0.8.0");
        assert_eq!(cache.get(false, never()).await.unwrap()[0].tag, "v0.8.0");
        assert!(matches!(cache.get(true, never()).await, Err(Unread::Limited(_))));
        reopen().await;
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
