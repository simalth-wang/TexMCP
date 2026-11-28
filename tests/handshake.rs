//! 端到端协议测试：拉起真实二进制，走 stdio，验证协议链路与骨架期已可用的能力。
//!
//! 覆盖：握手/版本协商、工具清单、占位工具报未实现、项目生命周期、
//! 文档工具与资源、视觉验收（inspect + image content block）、后端状态。
//! 不覆盖任何需要真实生图 API 的路径 —— 骨架期它们必然返回 NOT_IMPLEMENTED。

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};

/// 16×16 RGB 棋盘+渐变测试图，避免测试依赖外部素材。
const TEST_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 16, 0, 0, 0, 16, 8, 2, 0,
    0, 0, 144, 145, 104, 54, 0, 0, 1, 179, 73, 68, 65, 84, 120, 218, 13, 207, 17, 2, 69, 49, 12, 4,
    192, 127, 156, 98, 49, 176, 80, 44, 6, 131, 193, 96, 177, 88, 12, 6, 139, 189, 233, 254, 119,
    128, 129, 249, 177, 53, 246, 70, 105, 28, 13, 179, 65, 27, 172, 193, 27, 163, 113, 53, 238,
    198, 211, 144, 13, 213, 112, 27, 94, 251, 177, 117, 246, 78, 233, 28, 29, 179, 67, 59, 172,
    195, 59, 163, 115, 117, 238, 206, 211, 145, 29, 213, 113, 59, 94, 255, 128, 176, 11, 69, 56,
    4, 83, 160, 2, 19, 184, 48, 132, 75, 184, 133, 71, 144, 130, 18, 92, 193, 147, 15, 12, 246,
    65, 25, 28, 3, 115, 64, 7, 108, 192, 7, 99, 112, 13, 238, 193, 51, 144, 3, 53, 112, 7, 222,
    248, 161, 77, 244, 9, 153, 24, 147, 115, 82, 39, 109, 210, 39, 98, 98, 77, 236, 137, 51, 153,
    147, 53, 121, 39, 223, 252, 128, 162, 43, 68, 49, 148, 83, 169, 74, 83, 186, 34, 20, 75, 177,
    21, 71, 153, 202, 82, 94, 229, 211, 15, 24, 186, 65, 12, 195, 56, 141, 106, 52, 163, 27, 194,
    176, 12, 219, 112, 140, 105, 44, 227, 53, 62, 251, 128, 163, 59, 196, 49, 156, 211, 169, 78,
    115, 186, 35, 28, 203, 177, 29, 199, 153, 206, 114, 94, 231, 243, 47, 29, 236, 65, 9, 142, 192,
    12, 104, 192, 2, 30, 140, 224, 10, 238, 224, 9, 100, 160, 2, 55, 240, 226, 3, 139, 125, 81,
    22, 199, 194, 92, 208, 5, 91, 240, 197, 88, 92, 139, 123, 241, 44, 228, 66, 45, 220, 133, 183,
    62, 176, 217, 55, 101, 115, 108, 204, 13, 221, 176, 13, 223, 140, 205, 181, 185, 55, 207, 70,
    110, 212, 198, 221, 120, 251, 3, 135, 253, 80, 14, 199, 193, 60, 208, 3, 59, 240, 195, 56, 92,
    135, 251, 240, 28, 228, 65, 29, 220, 131, 119, 190, 116, 162, 39, 36, 49, 146, 51, 169, 73,
    75, 122, 34, 18, 43, 177, 19, 39, 153, 201, 74, 222, 228, 203, 15, 20, 122, 65, 10, 163, 56,
    139, 90, 180, 162, 23, 162, 176, 10, 187, 112, 138, 89, 172, 226, 45, 190, 250, 192, 69, 191,
    144, 139, 113, 57, 47, 245, 210, 46, 253, 34, 46, 214, 197, 190, 56, 151, 121, 89, 151, 247,
    242, 221, 15, 60, 244, 7, 121, 24, 143, 243, 81, 31, 237, 209, 31, 226, 97, 61, 236, 135, 243,
    152, 143, 245, 120, 31, 223, 251, 3, 62, 159, 101, 144, 177, 138, 195, 186, 0, 0, 0, 0, 73,
    69, 78, 68, 174, 66, 96, 130,
];

struct Harness {
    child: Child,
    reader: BufReader<ChildStdout>,
    workspace: PathBuf,
    next_id: i64,
}

impl Harness {
    fn start(tag: &str) -> Self {
        let workspace = std::env::temp_dir().join(format!(
            "texmcp-e2e-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&workspace).expect("create temp workspace");

        let mut child = Command::new(env!("CARGO_BIN_EXE_texmcp"))
            .arg("stdio")
            // 用临时目录当工作区：项目根 ./projects 与配置发现都隔离在这里
            .current_dir(&workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn texmcp");
        let reader = BufReader::new(child.stdout.take().expect("stdout piped"));
        Self { child, reader, workspace, next_id: 1 }
    }

    fn send(&mut self, message: Value) {
        let stdin = self.child.stdin.as_mut().expect("stdin piped");
        writeln!(stdin, "{}", serde_json::to_string(&message).unwrap()).expect("write line");
        stdin.flush().expect("flush");
    }

    fn recv(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).expect("read line");
        assert!(line.ends_with('\n'), "response must be newline-terminated");
        assert_eq!(line.matches('\n').count(), 1, "exactly one message per line");
        serde_json::from_str(line.trim_end()).expect("response is valid JSON")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let response = self.recv();
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], json!(id));
        response
    }

    fn init(&mut self) -> Value {
        let response = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "e2e", "version": "0.0.1" }
            }),
        );
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        response
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({ "name": name, "arguments": arguments }))
    }

    fn write_png(&self, name: &str) -> PathBuf {
        let path = self.workspace.join(name);
        std::fs::write(&path, TEST_PNG).expect("write png");
        path
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.workspace);
    }
}

#[test]
fn handshake_declares_tools_and_docs() {
    let mut harness = Harness::start("init");
    let init = harness.init();

    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "TexMCP");
    assert!(init["result"]["instructions"]
        .as_str()
        .unwrap_or_default()
        .contains("project_create"));

    let list = harness.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 27, "27 skills expected");

    for tool in tools {
        assert!(tool["name"].is_string());
        assert_eq!(tool["inputSchema"]["type"], "object");
    }

    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "project_create",
        "project_list",
        "project_status",
        "accept_candidate",
        "generate_texture",
        "refine_texture",
        "inpaint_regions",
        "place_overlays",
        "matte_extract",
        "fabric_weave",
        "material_ball",
        "adjust_regions",
        "brush_paint",
        "edit_alpha",
        "tune_response",
        "sample_texture",
        "tune_response",
        "derive_texture_maps",
        "repair_texture_seam",
        "export_texture_set",
        "draw_texture",
        "detail_texture",
        "inspect_texture",
        "preview_texture",
        "list_texture_docs",
        "read_texture_doc",
        "list_models",
        "provider_check",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
}

#[test]
fn skeleton_tools_report_not_implemented() {
    let mut harness = Harness::start("stub");
    harness.init();

    for tool in ["generate_texture", "derive_texture_maps", "export_texture_set"] {
        let response = harness.call(tool, json!({ "project_id": "demo" }));
        assert_eq!(
            response["error"]["code"], -32004,
            "{tool} must not pretend to succeed in skeleton"
        );
        assert!(response.get("result").is_none());
    }
}

#[test]
fn project_lifecycle_works() {
    let mut harness = Harness::start("project");
    harness.init();

    let created = harness.call(
        "project_create",
        json!({
            "name": "Rusty Steel",
            "target": "blender",
            "resolution": 1024,
            "channels": ["base_color", "normal", "roughness"]
        }),
    );
    let result = &created["result"];
    assert_eq!(result["isError"], false);
    let project_id = result["structuredContent"]["project"]["id"]
        .as_str()
        .expect("project id")
        .to_owned();
    assert!(project_id.starts_with("rusty-steel-"));
    // `dir` 是服务器视角的相对路径，按子进程工作区解析
    let dir_rel = result["structuredContent"]["dir"].as_str().unwrap();
    assert!(harness.workspace.join(dir_rel).join("candidates").is_dir());

    let status = harness.call("project_status", json!({ "project_id": project_id }));
    let structured = &status["result"]["structuredContent"];
    assert_eq!(structured["project"]["resolution"], 1024);
    assert_eq!(structured["project"]["target"], "blender");
    assert!(structured["next_steps"].as_array().unwrap().len() >= 2);
    let status_text = status["result"]["content"][0]["text"].as_str().unwrap();
    assert!(status_text.contains("下一步"), "status summary must hint the next step");

    let accepted = harness.call(
        "accept_candidate",
        json!({ "project_id": project_id, "candidate_id": "no-such-candidate" }),
    );
    assert_eq!(accepted["result"]["isError"], true, "unknown candidate must fail softly");

    let listed = harness.call("project_list", json!({}));
    assert_eq!(
        listed["result"]["structuredContent"]["projects"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // 清单作为资源可读
    let resource = harness.request(
        "resources/read",
        json!({ "uri": format!("texture://projects/{project_id}") }),
    );
    assert_eq!(resource["result"]["contents"][0]["mimeType"], "application/json");
}

#[test]
fn docs_tools_and_resources_expose_knowledge() {
    let mut harness = Harness::start("docs");
    harness.init();

    let list = harness.call("list_texture_docs", json!({}));
    let docs = list["result"]["structuredContent"]["docs"]
        .as_array()
        .expect("docs array");
    assert_eq!(docs.len(), 10, "10 built-in docs expected");

    let read = harness.call("read_texture_doc", json!({ "id": "pbr_channels" }));
    let body = read["result"]["content"][0]["text"].as_str().unwrap();
    assert!(body.contains("sRGB"), "docs must explain color space");
    assert!(body.contains("Y 轴"), "docs must explain normal Y flip");

    let resources = harness.request("resources/list", json!({}));
    let uris: Vec<&str> = resources["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    assert!(uris.contains(&"texture://docs/workflow"));

    let read_resource = harness.request(
        "resources/read",
        json!({ "uri": "texture://docs/workflow" }),
    );
    assert!(read_resource["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("project_create"));

    let unknown = harness.request("resources/read", json!({ "uri": "texture://docs/nope" }));
    assert_eq!(unknown["error"]["code"], -32002);
}

#[test]
fn inspect_and_preview_use_local_pixels() {
    let mut harness = Harness::start("vision");
    harness.init();

    let png = harness.write_png("probe.png");

    let inspected = harness.call("inspect_texture", json!({ "path": png.to_str().unwrap() }));
    let result = &inspected["result"];
    assert_eq!(result["isError"], false);
    let structured = &result["structuredContent"];
    assert_eq!(structured["meta"]["width"], 16);
    assert_eq!(structured["meta"]["height"], 16);
    assert!(structured["meta"]["power_of_two"].as_bool().unwrap());
    assert!(structured["seam"].is_object(), "seam report expected by default");
    assert!(!structured["findings"].as_array().unwrap().is_empty());

    let previewed = harness.call(
        "preview_texture",
        json!({ "path": png.to_str().unwrap(), "max_dim": 16 }),
    );
    let content = previewed["result"]["content"].as_array().unwrap();
    let image = content
        .iter()
        .find(|block| block["type"] == "image")
        .expect("image content block must be returned for multimodal clients");
    assert_eq!(image["mimeType"], "image/png");
    let data = image["data"].as_str().unwrap();
    assert!(data.len() > 100, "base64 payload must carry actual pixels");
}

#[test]
fn provider_tools_describe_missing_backend() {
    let mut harness = Harness::start("provider");
    harness.init();

    let checked = harness.call("provider_check", json!({}));
    let structured = &checked["result"]["structuredContent"];
    assert_eq!(structured["ready"], false, "no config means no backend");
    let checks = structured["checks"].as_array().unwrap();
    assert!(checks.iter().any(|c| c["status"] == "fail"));

    let models = harness.call("list_models", json!({}));
    assert_eq!(models["result"]["isError"], false, "listing models must not fail");
    assert!(models["result"]["structuredContent"]["default_model"]
        .as_str()
        .is_some());
}

#[test]
fn unknown_tool_and_unknown_method() {
    let mut harness = Harness::start("errors");
    harness.init();

    let unknown_tool = harness.call("nope", json!({}));
    assert_eq!(unknown_tool["error"]["code"], -32602);

    let unknown_method = harness.request("no/such/method", json!({}));
    assert_eq!(unknown_method["error"]["code"], -32601);
}

#[test]
fn requests_before_initialize_are_rejected() {
    let mut harness = Harness::start("gate");
    let early = harness.request("tools/list", json!({}));
    assert_eq!(early["error"]["code"], -32600);

    let ping = harness.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));
}

#[test]
fn malformed_json_gets_parse_error_and_server_survives() {
    let mut harness = Harness::start("parse");
    harness.init();

    {
        let stdin = harness.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{{ this is not json").unwrap();
        stdin.flush().unwrap();
    }

    let broken = harness.recv();
    assert_eq!(broken["error"]["code"], -32700);
    assert_eq!(broken["id"], Value::Null);

    let ping = harness.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));
}

#[test]
fn version_mismatch_falls_back_to_latest() {
    let mut harness = Harness::start("version");
    let init = harness.request(
        "initialize",
        json!({ "protocolVersion": "1999-01-01", "capabilities": {} }),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn vector_draw_and_detail_produce_candidates() {
    let mut harness = Harness::start("vector");
    harness.init();

    let created = harness.call(
        "project_create",
        json!({
            "name": "Vector Brick",
            "target": "blender",
            "resolution": 256,
            "channels": ["base_color", "normal", "roughness"]
        }),
    );
    let project_id = created["result"]["structuredContent"]["project"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // 一条跨越左边界、一条跨越上边界的色块，用来验证 tile_safe 的构造性无缝
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
        <rect width="1024" height="1024" fill="#b9b2a6"/>
        <rect x="8" y="8" width="248" height="112" fill="#9c4a38"/>
        <rect x="264" y="8" width="248" height="112" fill="#a24f3b"/>
        <rect x="520" y="8" width="248" height="112" fill="#964635"/>
        <rect x="-120" y="136" width="248" height="112" fill="#9d4b39"/>
        <rect x="136" y="136" width="248" height="112" fill="#a5513d"/>
        <rect x="392" y="136" width="248" height="112" fill="#984433"/>
      </svg>"##;

    let drawn = harness.call(
        "draw_texture",
        json!({ "project_id": project_id, "svg": svg, "resolution": 256, "name": "brick", "tile_safe": true }),
    );
    let result = &drawn["result"];
    assert_eq!(result["isError"], false, "draw must succeed: {}", result);
    let candidate_id = result["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    assert!(result["structuredContent"]["render"]["tile_safe"].as_bool().unwrap());
    assert!(result["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block["type"] == "image"), "draw must return a preview image");

    let detailed = harness.call(
        "detail_texture",
        json!({
            "project_id": project_id,
            "candidate_id": candidate_id,
            "grain": 0.2,
            "scratches": 5,
            "speckle": 3,
            "seed": 42
        }),
    );
    let detail_result = &detailed["result"];
    assert_eq!(detail_result["isError"], false, "{}", detail_result);
    let detail_id = detail_result["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    assert_eq!(detail_result["structuredContent"]["parent"], candidate_id);

    let status = harness.call("project_status", json!({ "project_id": project_id }));
    assert_eq!(
        status["result"]["structuredContent"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let accepted = harness.call(
        "accept_candidate",
        json!({ "project_id": project_id, "candidate_id": detail_id }),
    );
    assert_eq!(accepted["result"]["isError"], false);
    assert!(accepted["result"]["structuredContent"]["active"]["rel_path"]
        .as_str()
        .unwrap()
        .starts_with("active/"));

    let inspected = harness.call(
        "inspect_texture",
        json!({ "project_id": project_id, "candidate_id": detail_id }),
    );
    assert_eq!(inspected["result"]["structuredContent"]["meta"]["width"], 256);
    let verdict = inspected["result"]["structuredContent"]["seam"]["verdict"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(verdict, "seam", "tile_safe output must not have hard seams, got {verdict}");
}


/// 老床单全链路：矢量底图 → 织纹 → 抠霉斑 → 叠加 → 材质球。
/// 这条链不碰生图 API，全部本地算子，因此可以作为回归用例。
#[test]
fn bedsheet_material_chain_works() {
    let mut harness = Harness::start("bedsheet");
    harness.init();

    let created = harness.call(
        "project_create",
        json!({
            "name": "Old Bedsheet",
            "target": "blender",
            "resolution": 256,
            "channels": ["base_color", "roughness", "height"]
        }),
    );
    assert_eq!(created["result"]["isError"], false, "{}", created["result"]);
    let project_id = created["result"]["structuredContent"]["project"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // 1) 矢量底图：米白棉布 + 泛黄块 + 两道折痕
    let sheet_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
        <rect width="256" height="256" fill="#dbd5c6"/>
        <rect x="0" y="0" width="256" height="256" fill="#cdbf9a" opacity="0.18"/>
        <rect x="0" y="70" width="256" height="10" fill="#b9ae95" opacity="0.35"/>
        <rect x="0" y="188" width="256" height="6" fill="#efe9da" opacity="0.30"/>
        <rect x="18" y="150" width="60" height="46" fill="#c9b17a" opacity="0.22"/>
      </svg>"##;
    let drawn = harness.call(
        "draw_texture",
        json!({ "project_id": project_id, "svg": sheet_svg, "resolution": 256, "name": "sheet", "tile_safe": true }),
    );
    assert_eq!(drawn["result"]["isError"], false, "{}", drawn["result"]);
    let base_id = drawn["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();

    // 2) 织纹：平纹，整数周期
    let woven = harness.call(
        "fabric_weave",
        json!({
            "project_id": project_id,
            "candidate_id": base_id,
            "pattern": "plain",
            "threads": 48,
            "strength": 0.12,
            "sheen": 0.15
        }),
    );
    assert_eq!(woven["result"]["isError"], false, "{}", woven["result"]);
    let woven_id = woven["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();

    // 3) 造一张白底霉斑图，走真实抠图
    let mold_path = harness.workspace.join("mold.png");
    let mold = image::RgbaImage::from_fn(96, 96, |x, y| {
        let dx = x as f32 - 48.0;
        let dy = y as f32 - 46.0;
        let wobble = ((x as f32 * 0.11).sin() * 6.0) + ((y as f32 * 0.07).cos() * 4.0);
        if (dx * dx + dy * dy).sqrt() < 20.0 + wobble * 0.5 {
            image::Rgba([78, 84, 58, 255])
        } else {
            image::Rgba([250, 250, 248, 255])
        }
    });
    let mut mold_bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut mold_bytes);
    image::DynamicImage::ImageRgba8(mold)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&mold_path, mold_bytes).unwrap();

    let matte = harness.call(
        "matte_extract",
        json!({ "project_id": project_id, "source": mold_path.display().to_string(), "name": "mold" }),
    );
    assert_eq!(matte["result"]["isError"], false, "{}", matte["result"]);
    let structured = &matte["result"]["structuredContent"];
    let layer = structured["layer"].as_str().expect("layer path").to_owned();
    assert!(layer.starts_with("layers/"), "matte must land in layers/, got {layer}");
    let coverage = structured["report"]["alpha_coverage"].as_f64().unwrap();
    assert!(coverage > 0.05 && coverage < 0.45, "coverage {coverage}");
    assert!(matte["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block["type"] == "image"), "matte must return a preview image");

    // 4) 叠加：multiply + 轻微旋转
    let placed = harness.call(
        "place_overlays",
        json!({
            "project_id": project_id,
            "candidate_id": woven_id,
            "overlays": [{
                "asset": layer,
                "position": { "x": 0.62, "y": 0.34 },
                "size": { "w": 0.30, "h": 0.30 },
                "rotation_deg": 12.0,
                "opacity": 0.82,
                "blend": "multiply"
            }]
        }),
    );
    assert_eq!(placed["result"]["isError"], false, "{}", placed["result"]);
    let overlay_id = placed["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    assert!(placed["result"]["structuredContent"]["report"]["covered_ratio"].as_f64().unwrap() > 0.0);
    assert!(placed["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block["type"] == "image"), "overlay must return a preview image");

    // 5) 合成结果全部不透明，不应被误判为需要 opacity 通道
    let inspected = harness.call(
        "inspect_texture",
        json!({ "project_id": project_id, "candidate_id": overlay_id }),
    );
    assert_eq!(inspected["result"]["structuredContent"]["meta"]["has_alpha"], false, "{}", inspected["result"]);
    assert_ne!(inspected["result"]["structuredContent"]["seam"]["verdict"], "seam");

    // 6) 材质球
    let ball = harness.call(
        "material_ball",
        json!({ "project_id": project_id, "candidate_id": overlay_id, "size": 192, "shininess": 24.0 }),
    );
    assert_eq!(ball["result"]["isError"], false, "{}", ball["result"]);
    let ball_path = ball["result"]["structuredContent"]["path"].as_str().unwrap().to_owned();
    assert!(ball_path.contains("preview/ball-"), "ball path {ball_path}");
    assert!(ball["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .any(|block| block["type"] == "image"), "ball must be returned as an image block");

    std::fs::remove_dir_all(&harness.workspace).ok();
}

/// 精细编辑链路：区域调色 → 笔刷 → 数值采样 → alpha → 全局光感。
#[test]
fn fine_edit_chain_works() {
    let mut harness = Harness::start("fine-edit");
    harness.init();

    let created = harness.call(
        "project_create",
        json!({
            "name": "Fine Edit",
            "target": "unity",
            "resolution": 256,
            "channels": ["base_color", "roughness"]
        }),
    );
    let project_id = created["result"]["structuredContent"]["project"]["id"].as_str().unwrap().to_owned();

    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
        <rect width="256" height="256" fill="#8f8a80"/>
        <rect x="0" y="0" width="128" height="256" fill="#9a9488" opacity="0.5"/>
      </svg>"##;
    let drawn = harness.call(
        "draw_texture",
        json!({ "project_id": project_id, "svg": svg, "resolution": 256, "name": "base", "tile_safe": true }),
    );
    let base_id = drawn["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();

    // 1) 区域调色：右下角提亮 + 偏暖，中心贴边以验证环绕
    let adjusted = harness.call(
        "adjust_regions",
        json!({
            "project_id": project_id,
            "candidate_id": base_id,
            "regions": [{
                "shape": "ellipse",
                "box": { "x": 1.0, "y": 0.85, "w": 0.5, "h": 0.4 },
                "feather": 0.5,
                "brightness": 0.5,
                "temperature": 0.4
            }]
        }),
    );
    assert_eq!(adjusted["result"]["isError"], false, "{}", adjusted["result"]);
    let adjust_id = adjusted["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    let report = &adjusted["result"]["structuredContent"]["report"];
    assert!(report["covered_ratio"].as_f64().unwrap() > 0.05, "{}", report);

    // 2) 笔刷：画一条柔边高光，跨右边缘
    let brushed = harness.call(
        "brush_paint",
        json!({
            "project_id": project_id,
            "candidate_id": adjust_id,
            "strokes": [{
                "points": [[0.02, 0.2], [0.02, 0.45]],
                "width": 0.22,
                "color": "#e8dfc8",
                "opacity": 0.55,
                "hardness": 0.35,
                "blend": "screen"
            }]
        }),
    );
    assert_eq!(brushed["result"]["isError"], false, "{}", brushed["result"]);
    let brush_id = brushed["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    assert!(brushed["result"]["structuredContent"]["report"]["covered_ratio"].as_f64().unwrap() > 0.0);

    // 3) 采样：跨边的亮斑在右边缘也应该被测到
    let sampled = harness.call(
        "sample_texture",
        json!({
            "project_id": project_id,
            "candidate_id": brush_id,
            "regions": [
                { "label": "left-edge", "box": { "x": 0.02, "y": 0.32, "w": 0.1, "h": 0.2 } },
                { "label": "right-edge", "box": { "x": 0.98, "y": 0.32, "w": 0.1, "h": 0.2 } }
            ]
        }),
    );
    assert_eq!(sampled["result"]["isError"], false, "{}", sampled["result"]);
    let stats = sampled["result"]["structuredContent"]["regions"].as_array().unwrap();
    let left = stats[0]["mean_luma"].as_f64().unwrap();
    let right = stats[1]["mean_luma"].as_f64().unwrap();
    assert!((left - right).abs() < 0.06, "wrapped highlight should be symmetric: {left} vs {right}");
    assert_eq!(sampled["result"]["structuredContent"]["histogram_16"].as_array().unwrap().len(), 16);

    // 4) alpha：按亮度生成不透明度
    let alpha = harness.call(
        "edit_alpha",
        json!({ "project_id": project_id, "candidate_id": brush_id, "source": "luma", "low": 0.2, "high": 0.7, "gamma": 1.2 }),
    );
    assert_eq!(alpha["result"]["isError"], false, "{}", alpha["result"]);
    let alpha_id = alpha["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    let coverage = alpha["result"]["structuredContent"]["report"]["coverage"].as_f64().unwrap();
    let soft = alpha["result"]["structuredContent"]["report"]["soft_edge_ratio"].as_f64().unwrap();
    assert!(coverage > 0.005 && coverage < 0.9, "coverage {coverage}");
    assert!(soft > 0.3, "luma alpha must leave plenty of soft pixels, got {soft}");
    let inspected = harness.call("inspect_texture", json!({ "project_id": project_id, "candidate_id": alpha_id }));
    assert_eq!(inspected["result"]["structuredContent"]["meta"]["has_alpha"], true);

    // 5) 全局光感：提曝光，亮度均值必须上升
    let tuned = harness.call(
        "tune_response",
        json!({ "project_id": project_id, "candidate_id": brush_id, "exposure": 0.4, "shadows": 0.2, "gamma": 1.05 }),
    );
    assert_eq!(tuned["result"]["isError"], false, "{}", tuned["result"]);
    let tune_report = &tuned["result"]["structuredContent"]["report"];
    assert!(
        tune_report["luma_after"].as_f64().unwrap() > tune_report["luma_before"].as_f64().unwrap(),
        "{}", tune_report
    );
    let tuned_id = tuned["result"]["structuredContent"]["candidate_id"].as_str().unwrap().to_owned();
    let seam = harness.call("inspect_texture", json!({ "project_id": project_id, "candidate_id": tuned_id }));
    assert_ne!(seam["result"]["structuredContent"]["seam"]["verdict"], "seam", "point ops must not break tiling");

    std::fs::remove_dir_all(&harness.workspace).ok();
}
