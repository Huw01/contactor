use std::borrow::Cow;
use std::path::{Path, PathBuf};

const HOME: &[u8] = include_bytes!("../../../dashboard/home/index.html");
const HOME_APP: &[u8] = include_bytes!("../../../dashboard/home/app.js");
const HOME_SCENE: &[u8] = include_bytes!("../../../dashboard/home/scene.js");
const HOME_MAP: &[u8] = include_bytes!("../../../dashboard/home/map.js");
const HOME_COPY: &[u8] = include_bytes!("../../../dashboard/home/copy.js");
const DRIVES: &[u8] = include_bytes!("../../../dashboard/drives/index.html");
const COCKPIT: &[u8] = include_bytes!("../../../dashboard/cockpit/index.html");
const CONSUMER: &[u8] = include_bytes!("../../../dashboard/consumer/index.html");
const WIKI: &[u8] = include_bytes!("../../../dashboard/wiki/index.html");
const REPLAY: &[u8] = include_bytes!("../../../dashboard/replay/index.html");
const REPLAY_APP: &[u8] = include_bytes!("../../../dashboard/replay/app.js");
const REPLAY_GLUE: &[u8] = include_bytes!("../../../dashboard/replay/contactor_physics.js");
const REPLAY_WASM: &[u8] = include_bytes!("../../../dashboard/replay/contactor_physics_bg.wasm");
const REPLAY_THREE: &[u8] = include_bytes!("../../../dashboard/replay/three.module.js");
const REPLAY_FIXTURE: &[u8] = include_bytes!("../../../dashboard/replay/fixture.json");
const REPLAY_JUNIPER: &[u8] = include_bytes!("../../../dashboard/replay/juniper.json");
const REPLAY_CF: &[u8] = include_bytes!("../../../dashboard/replay/counterfactual.js");
const REPLAY_LEGAL: &[u8] = include_bytes!("../../../dashboard/replay/legal-speed.json");
const REPLAY_SPEC: &[u8] = include_bytes!("../../../dashboard/replay/spec.js");
const REPLAY_GLB: &[u8] = include_bytes!("../../../dashboard/replay/glb.js");
const FONT_BARLOW_500: &[u8] = include_bytes!("../../../dashboard/replay/fonts/barlow-condensed-500.woff2");
const FONT_BARLOW_600: &[u8] = include_bytes!("../../../dashboard/replay/fonts/barlow-condensed-600.woff2");
const FONT_PLEX: &[u8] = include_bytes!("../../../dashboard/replay/fonts/ibm-plex-mono-400.woff2");
const DASHCAM: &[u8] = include_bytes!("../../../dashboard/dashcam/index.html");
const DASHCAM_JS: &[u8] = include_bytes!("../../../dashboard/dashcam/contactor_dashcam.js");
const DASHCAM_WASM: &[u8] = include_bytes!("../../../dashboard/dashcam/contactor_dashcam_bg.wasm");
const SHELL: &[u8] = include_bytes!("../../../dashboard/shell/index.html");
const SHELL_CSS: &[u8] = include_bytes!("../../../dashboard/shell/shell.css");
const SHELL_APP: &[u8] = include_bytes!("../../../dashboard/shell/app.js");
const SHELL_STAGE: &[u8] = include_bytes!("../../../dashboard/shell/stage.js");
const SHELL_SHEET: &[u8] = include_bytes!("../../../dashboard/shell/sheet.js");
const SHELL_DATA: &[u8] = include_bytes!("../../../dashboard/shell/data.js");
const SHELL_GRAPH: &[u8] = include_bytes!("../../../dashboard/shell/graph.js");
const SCHEMA: &[u8] = include_bytes!("../../../dashboard/api/schema.json");
const REGISTRY: &[u8] = include_bytes!("../../../vehicles/registry.json");
pub const FIXTURE: &[u8] = include_bytes!("../../../dashboard/api/replay-fixture.json");

pub enum Asset {
    Embedded(&'static [u8]),
    Disk(PathBuf),
}

impl Asset {
    pub fn bytes(&self) -> std::io::Result<Cow<'static, [u8]>> {
        match self {
            Asset::Embedded(b) => Ok(Cow::Borrowed(b)),
            Asset::Disk(p) => std::fs::read(p).map(Cow::Owned),
        }
    }

    fn from_disk(path: PathBuf) -> Result<Asset, String> {
        if path.is_file() { Ok(Asset::Disk(path)) } else { Err(format!("missing {}", path.display())) }
    }
}

pub struct Site {
    pub home: Asset,
    pub home_app: Asset,
    pub home_scene: Asset,
    pub home_map: Asset,
    pub home_copy: Asset,
    pub drives: Asset,
    pub cockpit: Asset,
    pub consumer: Asset,
    pub wiki: Asset,
    pub replay: Asset,
    pub replay_app: Asset,
    pub replay_glue: Asset,
    pub replay_wasm: Asset,
    pub replay_three: Asset,
    pub replay_fixture: Asset,
    pub replay_juniper: Asset,
    pub replay_counterfactual: Asset,
    pub replay_legal: Asset,
    pub replay_spec: Asset,
    pub replay_glb_js: Asset,
    pub font_barlow_500: Asset,
    pub font_barlow_600: Asset,
    pub font_plex: Asset,
    pub dashcam: Asset,
    pub dashcam_js: Asset,
    pub dashcam_wasm: Asset,
    pub shell: Asset,
    pub shell_css: Asset,
    pub shell_app: Asset,
    pub shell_stage: Asset,
    pub shell_sheet: Asset,
    pub shell_data: Asset,
    pub shell_graph: Asset,
    pub model_glb: Option<Asset>,
    pub schema: Asset,
    pub registry: Asset,
    pub vendor_root: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    Drives,
    Cockpit,
    Consumer,
    Wiki,
    Replay,
    Dashcam,
    Shell,
}

pub fn page_for(path: &str) -> Option<Page> {
    match path {
        "/" | "/index.html" | "/home" | "/home/" => Some(Page::Home),
        "/drives" | "/drives/" => Some(Page::Drives),
        "/cockpit" | "/cockpit/" => Some(Page::Cockpit),
        "/consumer" | "/consumer/" => Some(Page::Consumer),
        "/wiki" | "/wiki/" => Some(Page::Wiki),
        "/replay" | "/replay/" | "/replay/index.html" => Some(Page::Replay),
        "/dashcam" | "/dashcam/" | "/dashcam/index.html" => Some(Page::Dashcam),
        "/shell" | "/shell/" | "/shell/index.html" => Some(Page::Shell),
        _ => None,
    }
}

impl Site {
    pub fn new(dashboard_dir: Option<&Path>, registry: Option<&Path>) -> Result<Site, String> {
        let registry = match registry {
            Some(p) => Asset::from_disk(p.to_path_buf())?,
            None => Asset::Embedded(REGISTRY),
        };
        match dashboard_dir {
            None => Ok(Site {
                home: Asset::Embedded(HOME),
                home_app: Asset::Embedded(HOME_APP),
                home_scene: Asset::Embedded(HOME_SCENE),
                home_map: Asset::Embedded(HOME_MAP),
                home_copy: Asset::Embedded(HOME_COPY),
                drives: Asset::Embedded(DRIVES),
                cockpit: Asset::Embedded(COCKPIT),
                consumer: Asset::Embedded(CONSUMER),
                wiki: Asset::Embedded(WIKI),
                replay: Asset::Embedded(REPLAY),
                replay_app: Asset::Embedded(REPLAY_APP),
                replay_glue: Asset::Embedded(REPLAY_GLUE),
                replay_wasm: Asset::Embedded(REPLAY_WASM),
                replay_three: Asset::Embedded(REPLAY_THREE),
                replay_fixture: Asset::Embedded(REPLAY_FIXTURE),
                replay_juniper: Asset::Embedded(REPLAY_JUNIPER),
                replay_counterfactual: Asset::Embedded(REPLAY_CF),
                replay_legal: Asset::Embedded(REPLAY_LEGAL),
                replay_spec: Asset::Embedded(REPLAY_SPEC),
                replay_glb_js: Asset::Embedded(REPLAY_GLB),
                font_barlow_500: Asset::Embedded(FONT_BARLOW_500),
                font_barlow_600: Asset::Embedded(FONT_BARLOW_600),
                font_plex: Asset::Embedded(FONT_PLEX),
                dashcam: Asset::Embedded(DASHCAM),
                dashcam_js: Asset::Embedded(DASHCAM_JS),
                dashcam_wasm: Asset::Embedded(DASHCAM_WASM),
                shell: Asset::Embedded(SHELL),
                shell_css: Asset::Embedded(SHELL_CSS),
                shell_app: Asset::Embedded(SHELL_APP),
                shell_stage: Asset::Embedded(SHELL_STAGE),
                shell_sheet: Asset::Embedded(SHELL_SHEET),
                shell_data: Asset::Embedded(SHELL_DATA),
                shell_graph: Asset::Embedded(SHELL_GRAPH),
                model_glb: optional_model(None),
                schema: Asset::Embedded(SCHEMA),
                registry,
                vendor_root: find_vendor(None),
            }),
            Some(d) => Ok(Site {
                home: Asset::from_disk(d.join("home/index.html"))?,
                home_app: Asset::from_disk(d.join("home/app.js"))?,
                home_scene: Asset::from_disk(d.join("home/scene.js"))?,
                home_map: Asset::from_disk(d.join("home/map.js"))?,
                home_copy: Asset::from_disk(d.join("home/copy.js"))?,
                drives: Asset::from_disk(d.join("drives/index.html"))?,
                cockpit: Asset::from_disk(d.join("cockpit/index.html"))?,
                consumer: Asset::from_disk(d.join("consumer/index.html"))?,
                wiki: Asset::from_disk(d.join("wiki/index.html"))?,
                replay: Asset::from_disk(d.join("replay/index.html"))?,
                replay_app: Asset::from_disk(d.join("replay/app.js"))?,
                replay_glue: Asset::from_disk(d.join("replay/contactor_physics.js"))?,
                replay_wasm: Asset::from_disk(d.join("replay/contactor_physics_bg.wasm"))?,
                replay_three: Asset::from_disk(d.join("replay/three.module.js"))?,
                replay_fixture: Asset::from_disk(d.join("replay/fixture.json"))?,
                replay_juniper: Asset::from_disk(d.join("replay/juniper.json"))?,
                replay_counterfactual: Asset::from_disk(d.join("replay/counterfactual.js"))?,
                replay_legal: Asset::from_disk(d.join("replay/legal-speed.json"))?,
                replay_spec: Asset::from_disk(d.join("replay/spec.js"))?,
                replay_glb_js: Asset::from_disk(d.join("replay/glb.js"))?,
                font_barlow_500: Asset::from_disk(d.join("replay/fonts/barlow-condensed-500.woff2"))?,
                font_barlow_600: Asset::from_disk(d.join("replay/fonts/barlow-condensed-600.woff2"))?,
                font_plex: Asset::from_disk(d.join("replay/fonts/ibm-plex-mono-400.woff2"))?,
                dashcam: Asset::from_disk(d.join("dashcam/index.html"))?,
                dashcam_js: Asset::from_disk(d.join("dashcam/contactor_dashcam.js"))?,
                dashcam_wasm: Asset::from_disk(d.join("dashcam/contactor_dashcam_bg.wasm"))?,
                shell: Asset::from_disk(d.join("shell/index.html"))?,
                shell_css: Asset::from_disk(d.join("shell/shell.css"))?,
                shell_app: Asset::from_disk(d.join("shell/app.js"))?,
                shell_stage: Asset::from_disk(d.join("shell/stage.js"))?,
                shell_sheet: Asset::from_disk(d.join("shell/sheet.js"))?,
                shell_data: Asset::from_disk(d.join("shell/data.js"))?,
                shell_graph: Asset::from_disk(d.join("shell/graph.js"))?,
                model_glb: optional_model(Some(d)),
                schema: Asset::from_disk(d.join("api/schema.json"))?,
                registry,
                vendor_root: find_vendor(Some(d)),
            }),
        }
    }

    pub fn page(&self, p: Page) -> &Asset {
        match p {
            Page::Home => &self.home,
            Page::Drives => &self.drives,
            Page::Cockpit => &self.cockpit,
            Page::Consumer => &self.consumer,
            Page::Wiki => &self.wiki,
            Page::Replay => &self.replay,
            Page::Dashcam => &self.dashcam,
            Page::Shell => &self.shell,
        }
    }

    pub fn extra(&self, path: &str) -> Option<(&Asset, &'static str)> {
        let js = "text/javascript; charset=utf-8";
        let wasm = "application/wasm";
        let json = "application/json; charset=utf-8";
        match path {
            "/replay/app.js" => Some((&self.replay_app, js)),
            "/replay/contactor_physics.js" => Some((&self.replay_glue, js)),
            "/replay/contactor_physics_bg.wasm" => Some((&self.replay_wasm, wasm)),
            "/replay/three.module.js" => Some((&self.replay_three, js)),
            "/replay/fixture.json" => Some((&self.replay_fixture, json)),
            "/replay/juniper.json" => Some((&self.replay_juniper, json)),
            "/replay/counterfactual.js" => Some((&self.replay_counterfactual, js)),
            "/replay/legal-speed.json" => Some((&self.replay_legal, json)),
            "/replay/spec.js" => Some((&self.replay_spec, js)),
            "/lab/app.js" => Some((&self.home_app, js)),
            "/lab/scene.js" => Some((&self.home_scene, js)),
            "/lab/map.js" => Some((&self.home_map, js)),
            "/lab/copy.js" => Some((&self.home_copy, js)),
            "/replay/glb.js" => Some((&self.replay_glb_js, js)),
            "/dashcam/contactor_dashcam.js" => Some((&self.dashcam_js, js)),
            "/dashcam/contactor_dashcam_bg.wasm" => Some((&self.dashcam_wasm, wasm)),
            "/shell/shell.css" => Some((&self.shell_css, "text/css; charset=utf-8")),
            "/shell/app.js" => Some((&self.shell_app, js)),
            "/shell/stage.js" => Some((&self.shell_stage, js)),
            "/shell/sheet.js" => Some((&self.shell_sheet, js)),
            "/shell/data.js" => Some((&self.shell_data, js)),
            "/shell/graph.js" => Some((&self.shell_graph, js)),
            "/replay/fonts/barlow-condensed-500.woff2" => Some((&self.font_barlow_500, "font/woff2")),
            "/replay/fonts/barlow-condensed-600.woff2" => Some((&self.font_barlow_600, "font/woff2")),
            "/replay/fonts/ibm-plex-mono-400.woff2" => Some((&self.font_plex, "font/woff2")),
            "/assets/model-y.glb" => self.model_glb.as_ref().map(|a| (a, "model/gltf-binary")),
            _ => None,
        }
    }

    pub fn vendor_file(&self, url: &str) -> Option<(PathBuf, &'static str)> {
        let rel = url.strip_prefix("/vendor/")?;
        let rel = decode_pct(rel).replace("Noto Sans Regular", "NotoSansRegular").replace("Noto Sans Medium", "NotoSansMedium");
        if rel.is_empty() || rel.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            return None;
        }
        if !rel.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | ' ' | '@')) {
            return None;
        }
        let root = self.vendor_root.as_ref()?;
        let full = root.join(&rel);
        full.is_file().then_some((full, vendor_type(&rel)))
    }
}

fn find_vendor(dashboard_dir: Option<&Path>) -> Option<PathBuf> {
    let mut cands = Vec::new();
    if let Some(d) = dashboard_dir {
        cands.push(d.join("vendor"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join("dashboard/vendor"));
        cands.push(cwd.join("../dashboard/vendor"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..8 {
            let Some(d) = dir else { break };
            cands.push(d.join("dashboard/vendor"));
            dir = d.parent().map(Path::to_path_buf);
        }
    }
    cands.into_iter().find(|p| p.join("maplibre/maplibre-gl.mjs").is_file())
}

fn decode_pct(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn vendor_type(path: &str) -> &'static str {
    if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "text/javascript; charset=utf-8"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".pbf") {
        "application/x-protobuf"
    } else {
        "application/octet-stream"
    }
}

fn optional_model(dashboard_dir: Option<&Path>) -> Option<Asset> {
    let mut paths = Vec::new();
    if let Some(d) = dashboard_dir {
        paths.push(d.join("assets/model-y.glb"));
    }
    paths.push(PathBuf::from("dashboard/assets/model-y.glb"));
    paths.into_iter().find(|p| p.is_file()).map(Asset::Disk)
}
