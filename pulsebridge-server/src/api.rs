use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use crate::capture::ScreenCapturer;
use crate::models::{ChatStep, IdeWindowInfo};
use crate::state::SharedState;

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub pin: String,
}

#[derive(Debug, Deserialize)]
pub struct FrameQuery {
    pub window_id: Option<isize>,
    pub quality: Option<u8>,
    pub token: Option<String>,
}

use axum::extract::ConnectInfo;
use std::net::SocketAddr;

#[derive(Debug, Deserialize)]
pub struct AuthHeaderQuery {
    pub token: Option<String>,
    pub project: Option<String>,
    pub conversation_id: Option<String>,
    pub path: Option<String>,
    pub depth: Option<usize>,
    pub days: Option<u64>,
    pub max_age_days: Option<u64>,
}

pub async fn login_handler(
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(payload): Json<LoginRequest>,
) -> impl IntoResponse {
    // Key rate limiter on physical socket peer IP to prevent spoofing.
    // Only inspect CF-Connecting-IP / X-Forwarded-For if connection is from local proxy (loopback).
    let client_ip = crate::auth::extract_client_ip(addr, &headers);

    match state.auth().verify_pin_and_issue_token(&client_ip, &payload.pin) {
        Ok(token) => (
            StatusCode::OK,
            Json(json!({
                "success": true,
                "token": token,
                "message": "Authentication successful"
            })),
        ),
        Err(err) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "success": false,
                "message": err
            })),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct QrCodeQuery {
    pub mode: Option<String>,
    pub token: Option<String>,
}

pub async fn qr_code_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<QrCodeQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;

    match state.auth().get_qr_svg(query.mode.as_deref()) {
        Ok(svg) => Ok((
            StatusCode::OK,
            [(header::CONTENT_TYPE, "image/svg+xml")],
            svg,
        )),
        Err(err) => Ok((
            StatusCode::INTERNAL_SERVER_ERROR,
            [(header::CONTENT_TYPE, "text/plain")],
            format!("Error generating QR: {err}"),
        )),
    }
}

pub async fn status_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<AuthHeaderQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;

    let task = state.get_task_progress();
    let telemetry = state.get_telemetry();
    let windows = ScreenCapturer::list_ide_windows();

    Ok(Json(json!({
        "task": task,
        "telemetry": telemetry,
        "windows": windows
    })))
}

pub async fn chat_steps_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<AuthHeaderQuery>,
) -> Result<Json<Vec<ChatStep>>, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;

    let days = query.days.or(query.max_age_days).unwrap_or(30);
    let cutoff_millis = chrono::Utc::now().timestamp_millis() - (days as i64 * 24 * 3600 * 1000);

    if let Some(ref cid) = query.conversation_id {
        if !cid.trim().is_empty() && !cid.eq_ignore_ascii_case("ALL") {
            if !crate::workspace::is_valid_conv_id(cid) {
                return Err(StatusCode::BAD_REQUEST);
            }
            let is_workspace_id = cid.starts_with("project-")
                || cid.starts_with("cursor-")
                || cid.starts_with("vscode-")
                || cid.eq_ignore_ascii_case("pulsebridge");

            if is_workspace_id {
                let resolved_proj_name = state
                    .resolve_project_by_id(cid)
                    .map(|p| p.project_name)
                    .unwrap_or_else(|| {
                        cid.strip_prefix("project-")
                            .or_else(|| cid.strip_prefix("cursor-"))
                            .or_else(|| cid.strip_prefix("vscode-"))
                            .unwrap_or(cid)
                            .to_string()
                    });

                let mut steps = state.get_recent_steps_filtered(Some(&resolved_proj_name), None);
                if steps.is_empty() {
                    // Find most recent conversation belonging to this project in state.projects
                    let matching_convs: Vec<String> = state
                        .get_project_chats_filtered(Some(days))
                        .into_iter()
                        .filter(|p| {
                            p.project_name.eq_ignore_ascii_case(&resolved_proj_name)
                                && !p.id.starts_with("project-")
                                && !p.id.starts_with("cursor-")
                                && !p.id.starts_with("vscode-")
                        })
                        .take(3)
                        .map(|p| p.id)
                        .collect();

                    for conv_uuid in matching_convs {
                        let mut disk = load_historical_steps_for_conversation(&conv_uuid, days);
                        steps.append(&mut disk);
                    }
                }

                let filtered: Vec<ChatStep> = steps
                    .into_iter()
                    .filter(|s| {
                        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s.timestamp) {
                            dt.timestamp_millis() >= cutoff_millis
                        } else {
                            true
                        }
                    })
                    .collect();
                return Ok(Json(filtered));
            }

            // Specific conversation UUID or ID: merge disk history + in-memory steps
            let mut combined = load_historical_steps_for_conversation(cid, days);
            let mem = state.get_recent_steps_filtered(query.project.as_deref(), Some(cid));
            for m in mem {
                if !combined.iter().any(|existing| existing.id == m.id) {
                    combined.push(m);
                }
            }

            let filtered: Vec<ChatStep> = combined
                .into_iter()
                .filter(|s| {
                    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s.timestamp) {
                        dt.timestamp_millis() >= cutoff_millis
                    } else {
                        true
                    }
                })
                .collect();
            return Ok(Json(filtered));
        }
    }

    if query.project.is_some() {
        let list = state.get_recent_steps_filtered(
            query.project.as_deref(),
            None,
        );
        let filtered: Vec<ChatStep> = list.into_iter().filter(|s| {
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s.timestamp) {
                dt.timestamp_millis() >= cutoff_millis
            } else {
                true
            }
        }).collect();
        Ok(Json(filtered))
    } else {
        let list = state.get_recent_steps();
        let filtered: Vec<ChatStep> = list.into_iter().filter(|s| {
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&s.timestamp) {
                dt.timestamp_millis() >= cutoff_millis
            } else {
                true
            }
        }).collect();
        Ok(Json(filtered))
    }
}

pub async fn project_structure_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<AuthHeaderQuery>,
) -> Result<Json<crate::models::ProjectStructureResponse>, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;

    let req_project = query
        .project
        .as_deref()
        .or(query.path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let target_dir = resolve_sandboxed_project_directory(&state, req_project)
        .ok_or(StatusCode::FORBIDDEN)?;

    let proj_name = target_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| req_project.unwrap_or("Workspace").to_string());
    let root_path_str = target_dir.to_string_lossy().to_string();

    let max_depth = query.depth.unwrap_or(2).min(3);
    let entries = scan_directory_tree(&target_dir, &target_dir, max_depth, 0);

    Ok(Json(crate::models::ProjectStructureResponse {
        project_name: proj_name,
        root_path: root_path_str,
        entries,
    }))
}

fn resolve_sandboxed_project_directory(
    state: &SharedState,
    input: Option<&str>,
) -> Option<std::path::PathBuf> {
    let roots = crate::workspace::approved_workspace_roots(Some(state));
    let Some(req) = input else {
        let def = crate::workspace::default_workspace_root();
        return crate::workspace::is_path_within_approved_roots(&def, &roots);
    };

    // 1. Check registered project by ID or name
    if let Some(proj) = state.resolve_project_by_id(req) {
        if let Some(ref proj_path) = proj.project_path {
            if let Some(valid) =
                crate::workspace::is_path_within_approved_roots(std::path::Path::new(proj_path), &roots)
            {
                return Some(valid);
            }
        }
    }

    // 2. Direct path check (must canonicalize inside approved workspace roots)
    let p = std::path::Path::new(req);
    if p.is_absolute() {
        return crate::workspace::is_path_within_approved_roots(p, &roots);
    }

    // 3. Match by approved root folder name (case-insensitive)
    for root in &roots {
        if let Some(name) = root.file_name().and_then(|n| n.to_str()) {
            if name.eq_ignore_ascii_case(req) {
                return Some(root.clone());
            }
        }
    }

    // 4. Relative subdirectory inside approved roots (sandbox prevents '..' escape)
    for root in &roots {
        let candidate = root.join(req);
        if let Some(valid) = crate::workspace::is_path_within_approved_roots(&candidate, &roots) {
            return Some(valid);
        }
    }

    None
}

fn scan_directory_tree(
    root: &std::path::Path,
    current: &std::path::Path,
    max_depth: usize,
    depth: usize,
) -> Vec<crate::models::ProjectFileEntry> {
    if depth >= max_depth || !current.exists() {
        return Vec::new();
    }

    let mut entries = Vec::new();
    let read_res = match std::fs::read_dir(current) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };

    let ignored_names = [
        ".git", "node_modules", "target", "dist", ".gemini", "__pycache__",
        ".venv", ".next", ".turbo", "build", "out", ".idea", ".vscode", "tmp", "temp"
    ];

    let mut dir_items = Vec::new();
    let mut file_items = Vec::new();

    for entry in read_res.flatten() {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || ignored_names.iter().any(|&ign| ign.eq_ignore_ascii_case(&name)) {
            continue;
        }

        let full_path = entry.path();
        let is_dir = ft.is_dir();
        if is_dir {
            let Some(canon_child) = crate::workspace::canonicalize_normalized(&full_path) else {
                continue;
            };
            if !canon_child.starts_with(root) {
                continue;
            }
        }
        let rel_path = full_path.strip_prefix(root)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| name.clone());
        let size = if is_dir { 0 } else { entry.metadata().map(|m| m.len()).unwrap_or(0) };

        if is_dir {
            dir_items.push((name, rel_path, full_path, size));
        } else {
            file_items.push((name, rel_path, full_path, size));
        }
    }

    dir_items.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    file_items.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

    for (name, rel_path, full_path, size) in dir_items.into_iter().take(30) {
        let children = if depth + 1 < max_depth {
            Some(scan_directory_tree(root, &full_path, max_depth, depth + 1))
        } else {
            None
        };
        entries.push(crate::models::ProjectFileEntry {
            name,
            relative_path: rel_path,
            is_dir: true,
            size,
            children,
        });
    }

    for (name, rel_path, _full_path, size) in file_items.into_iter().take(40) {
        entries.push(crate::models::ProjectFileEntry {
            name,
            relative_path: rel_path,
            is_dir: false,
            size,
            children: None,
        });
    }

    entries
}

pub async fn telemetry_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<AuthHeaderQuery>,
) -> Result<Json<crate::models::SystemTelemetry>, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;
    Ok(Json(state.get_telemetry()))
}

fn load_historical_steps_for_conversation(conv_id: &str, max_age_days: u64) -> Vec<ChatStep> {
    if !crate::workspace::is_valid_conv_id(conv_id) {
        return Vec::new();
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    let brain_dir = std::path::Path::new(&home)
        .join(".gemini")
        .join("antigravity")
        .join("brain");
    let transcript = brain_dir
        .join(conv_id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");

    let (proj_name, conv_title) =
        crate::watchers::antigravity::AntigravityWatcher::detect_project_and_title_for_conv(conv_id, &brain_dir);

    let cutoff_millis = chrono::Utc::now().timestamp_millis() - (max_age_days as i64 * 24 * 3600 * 1000);

    let mut steps: Vec<ChatStep> = Vec::new();
    if let Ok(mut file) = std::fs::File::open(&transcript) {
        use std::io::{BufRead, Seek, SeekFrom};
        let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if file_len > 1_048_576 {
            let _ = file.seek(SeekFrom::Start(file_len - 786_432));
        }
        let mut reader = std::io::BufReader::new(file);
        if file_len > 1_048_576 {
            let mut discard = String::new();
            let _ = reader.read_line(&mut discard);
        }

        for line in reader.lines().flatten() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
                    if let Some(mut step) = crate::watchers::antigravity::AntigravityWatcher::parse_json_step(&v, conv_id) {
                        let within_cutoff = if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&step.timestamp) {
                            dt.timestamp_millis() >= cutoff_millis
                        } else {
                            true
                        };
                        if !within_cutoff {
                            continue;
                        }

                        step.project_name = Some(proj_name.clone());
                        step.conversation_id = Some(conv_id.to_string());
                        step.conversation_title = Some(conv_title.clone());

                        if step.step_type == "TOOL_OUTPUT" {
                            let mut paired = false;
                            for existing in steps.iter_mut().rev() {
                                if existing.step_type == "PLANNER_RESPONSE" {
                                    if let Some(ref mut calls) = existing.tool_calls {
                                        if let Some(pending) = calls.iter_mut().find(|tc| tc.output.is_none()) {
                                            pending.output = step.content.clone();
                                            pending.status = Some(step.status.clone());
                                            paired = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            if !paired {
                                steps.push(step);
                            }
                        } else {
                            steps.push(step);
                        }
                    }
                }
            }
        }
    }
    steps
}

pub async fn list_projects_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<AuthHeaderQuery>,
) -> Result<Json<Vec<crate::models::ProjectChatInfo>>, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;
    let days = query.days.or(query.max_age_days).unwrap_or(30);
    Ok(Json(state.get_project_chats_filtered(Some(days))))
}

pub async fn list_windows_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<AuthHeaderQuery>,
) -> Result<Json<Vec<IdeWindowInfo>>, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;
    Ok(Json(ScreenCapturer::list_ide_windows()))
}

pub async fn preview_frame_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<FrameQuery>,
) -> Result<Response, StatusCode> {
    verify_auth(&state, &headers, query.token.as_deref())?;

    let quality = query.quality.unwrap_or(65);
    let jpeg_bytes = match query.window_id {
        Some(hwnd) if hwnd > 0 => ScreenCapturer::capture_window(hwnd, quality),
        _ => ScreenCapturer::capture_desktop(quality),
    };

    match jpeg_bytes {
        Ok(bytes) => {
            let mut response = bytes.into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("image/jpeg"),
            );
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store, no-cache, must-revalidate"),
            );
            Ok(response)
        }
        Err(err) => {
            tracing::error!("Screen capture error: {}", err);
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

pub fn verify_auth(
    state: &SharedState,
    headers: &HeaderMap,
    query_token: Option<&str>,
) -> Result<(), StatusCode> {
    // 1. Prefer Authorization Bearer header
    if let Some(auth_val) = headers.get(header::AUTHORIZATION) {
        if let Ok(auth_str) = auth_val.to_str() {
            if let Some(token) = auth_str.strip_prefix("Bearer ") {
                if state.auth().is_token_valid(token.trim()) {
                    return Ok(());
                }
            }
        }
    }

    // 2. Fallback to query token for legacy callers
    if let Some(tok) = query_token {
        if state.auth().is_token_valid(tok) {
            return Ok(());
        }
    }

    Err(StatusCode::UNAUTHORIZED)
}
