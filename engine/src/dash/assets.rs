use std::borrow::Cow;
use std::path::{Path, PathBuf};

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
    pub model_glb: Option<Asset>,
    pub schema: Asset,
    pub registry: Asset,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Drives,
    Cockpit,
    Consumer,
    Wiki,
    Replay,
}

pub fn page_for(path: &str) -> Option<Page> {
    match path {
        "/" | "/index.html" | "/drives" | "/drives/" => Some(Page::Drives),
        "/cockpit" | "/cockpit/" => Some(Page::Cockpit),
        "/consumer" | "/consumer/" => Some(Page::Consumer),
        "/wiki" | "/wiki/" => Some(Page::Wiki),
        "/replay" | "/replay/" | "/replay/index.html" => Some(Page::Replay),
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
                model_glb: optional_model(None),
                schema: Asset::Embedded(SCHEMA),
                registry,
            }),
            Some(d) => Ok(Site {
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
                model_glb: optional_model(Some(d)),
                schema: Asset::from_disk(d.join("api/schema.json"))?,
                registry,
            }),
        }
    }

    pub fn page(&self, p: Page) -> &Asset {
        match p {
            Page::Drives => &self.drives,
            Page::Cockpit => &self.cockpit,
            Page::Consumer => &self.consumer,
            Page::Wiki => &self.wiki,
            Page::Replay => &self.replay,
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
            "/replay/glb.js" => Some((&self.replay_glb_js, js)),
            "/replay/fonts/barlow-condensed-500.woff2" => Some((&self.font_barlow_500, "font/woff2")),
            "/replay/fonts/barlow-condensed-600.woff2" => Some((&self.font_barlow_600, "font/woff2")),
            "/replay/fonts/ibm-plex-mono-400.woff2" => Some((&self.font_plex, "font/woff2")),
            "/assets/model-y.glb" => self.model_glb.as_ref().map(|a| (a, "model/gltf-binary")),
            _ => None,
        }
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
