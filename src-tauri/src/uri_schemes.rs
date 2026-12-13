//! 自定义协议：icon://（文件图标）与 clipimg://（剪贴板缩略图）。
//!
//! 页面里只留一个短 URL，图片本体按需读盘 / 抽取，由 WebView2 自己缓存。
//! 旧版把 base64 塞进 JS 堆，几十张原图就是 150MB，一次完整 GC 整页冻结 0.6 秒。

use crate::icons;
use crate::models::AppState;
use crate::util::{b64url_decode, strip_verbatim_prefix_str};
use std::path::PathBuf;
use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Manager};

type PngResponse = Response<Vec<u8>>;

fn png_response(bytes: Vec<u8>) -> PngResponse {
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "image/png")
        // 地址里带修改时间 / 文件名：文件不变图标就不变，可以让浏览器长期缓存
        .header("Cache-Control", "public, max-age=86400")
        .body(bytes)
        .unwrap_or_else(|_| not_found())
}

fn not_found() -> PngResponse {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Vec::new())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

/// 只放行扫过的目录：前端拿任意路径来请求只会得到 404，
/// 不会被当成「文件是否存在」的探测接口。
/// 校验的是父目录而不是条目本身：桌面上的符号链接 / 目录联接 canonicalize 后会指向根目录之外，
/// 父目录仍然是扫过的那个目录，条目名又只是一段普通文件名，挡得住 ../ 穿越
fn icon_path_allowed(app: &AppHandle, path: &str) -> bool {
    let p = PathBuf::from(path);
    if p.file_name().is_none() {
        return false;
    }
    let Some(parent) = p.parent() else {
        return false;
    };
    let Ok(parent_canon) = parent.canonicalize() else {
        return false;
    };
    let state = app.state::<AppState>();
    let Ok(roots) = state.allowed_icon_roots.lock() else {
        return false;
    };
    roots.iter().any(|root| parent_canon.starts_with(root))
}

/// http://icon.localhost/<base64url 路径>.png?m=<修改时间>&g=<缓存代>
pub fn handle_icon(app: &AppHandle, request: &Request<Vec<u8>>) -> PngResponse {
    let segment = request.uri().path().trim_start_matches('/');
    let Some(encoded) = segment.strip_suffix(".png") else {
        return not_found();
    };
    let Some(path) = b64url_decode(encoded) else {
        return not_found();
    };
    // 索引里曾经存过 canonicalize 的扩展路径。协议入口再剥一次，
    // 旧地址和新地址都按 Shell 认的普通路径去抽。
    let path = strip_verbatim_prefix_str(&path);
    if !icon_path_allowed(app, &path) {
        return not_found();
    }
    match icons::serve_icon_png(&PathBuf::from(&path)) {
        Some(png) => png_response(png),
        None => not_found(),
    }
}

/// http://clipimg.localhost/<base64url 文件名>
pub fn handle_clipimg(request: &Request<Vec<u8>>) -> PngResponse {
    let segment = request.uri().path().trim_start_matches('/');
    let Some(name) = b64url_decode(segment) else {
        return not_found();
    };
    match crate::clipboard_watch::serve_clip_thumb(&name) {
        Some(png) => png_response(png),
        None => not_found(),
    }
}
