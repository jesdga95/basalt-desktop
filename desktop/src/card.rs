// Use the dashboard's canvas drawing code in a private, short-lived view. Project previews never use this bridge.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use wry::{NewWindowResponse, WebViewBuilder};

const POSES: [(&str, &[u8]); 6] = [
    ("wave", include_bytes!("../assets/benchmark/salty-card-wave.webp")),
    ("hex", include_bytes!("../assets/benchmark/salty-card-hex.webp")),
    ("focus", include_bytes!("../assets/benchmark/salty-card-focus.webp")),
    ("rune", include_bytes!("../assets/benchmark/salty-card-rune.webp")),
    ("orbs", include_bytes!("../assets/benchmark/salty-card-orbs.webp")),
    ("overcharge", include_bytes!("../assets/benchmark/salty-card-overcharge.webp")),
];

pub fn next_pose(last: Option<usize>) -> usize {
    let seed =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos() as usize;
    match last {
        Some(i) => (i + 1 + seed % (POSES.len() - 1)) % POSES.len(),
        None => seed % POSES.len(),
    }
}
fn document(result: &Value, pose: Option<usize>) -> String {
    let (name, art) = pose.map(|i| POSES[i]).unwrap_or_default();
    let data = serde_json::json!({"model":result["model"],"gpu":result["gpu"],"build":result["build"],"at":result["at"],"rows":result["rows"]});
    let data = data.to_string().replace('<', "\\u003c");
    let draw = include_str!("../assets/benchmark/draw.js");
    let sans = STANDARD.encode(include_bytes!("../assets/geist.ttf"));
    let mono = STANDARD.encode(include_bytes!("../assets/geist-mono.ttf"));
    let image = STANDARD.encode(art);
    format!(
        r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; font-src data:; img-src data:">
<style>@font-face{{font-family:Geist;src:url(data:font/ttf;base64,{sans});font-weight:100 900}}
@font-face{{font-family:'Geist Mono';src:url(data:font/ttf;base64,{mono});font-weight:100 900}}</style>
<canvas width="1200" height="630"></canvas><script type="module">
{draw}
try {{
 const result = JSON.parse(document.querySelector('#result').textContent);
 await Promise.all([document.fonts.load('500 24px Geist'),document.fonts.load('500 24px "Geist Mono"')]);
 const card={{...result,pose:"{name}",markImg:await markImage(),date:new Date(result.at).toLocaleDateString("en-GB",{{day:"numeric",month:"short",year:"numeric"}})}};
 if(card.pose){{card.saltyImg=new Image();card.saltyImg.src="data:image/webp;base64,{image}";await card.saltyImg.decode()}}
 const canvas=document.querySelector('canvas');
 drawCard(canvas,card);
 window.ipc.postMessage(canvas.toDataURL('image/png'));
}} catch(e) {{window.ipc.postMessage(String(e))}}
</script><script type="application/json" id="result">{data}</script>"#
    )
}
pub fn builder(result: &Value, pose: Option<usize>, send: async_channel::Sender<String>) -> WebViewBuilder<'static> {
    WebViewBuilder::new()
        .with_incognito(true)
        .with_visible(false)
        .with_focused(false)
        .with_clipboard(false)
        .with_devtools(false)
        .with_navigation_handler(|url| url == "about:blank")
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_ipc_handler(move |request| {
            let _ = send.try_send(request.into_body());
        })
        .with_html(document(result, pose))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_fields_stay_data_and_poses_change() {
        let doc = document(&serde_json::json!({"model":"</script><img src=x>","gpu":"A&B"}), Some(1));
        assert!(!doc.contains("<img src=x>"));
        assert!(doc.contains(r#"\u003c/script>"#));
        assert!(doc.contains("default-src 'none'"));
        for i in 0..POSES.len() {
            let next = next_pose(Some(i));
            assert!(next < POSES.len());
            assert_ne!(next, i);
        }
    }
}
