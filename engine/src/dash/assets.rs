use std::borrow::Cow;
use std::path::{Path, PathBuf};

const COCKPIT: &[u8] = include_bytes!("../../../dashboard/cockpit/index.html");
const CONSUMER: &[u8] = include_bytes!("../../../dashboard/consumer/index.html");
const WIKI: &[u8] = include_bytes!("../../../dashboard/wiki/index.html");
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
    pub cockpit: Asset,
    pub consumer: Asset,
    pub wiki: Asset,
    pub schema: Asset,
    pub registry: Asset,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Cockpit,
    Consumer,
    Wiki,
}

pub fn page_for(path: &str) -> Option<Page> {
    match path {
        "/" | "/index.html" | "/cockpit" | "/cockpit/" => Some(Page::Cockpit),
        "/consumer" | "/consumer/" => Some(Page::Consumer),
        "/wiki" | "/wiki/" => Some(Page::Wiki),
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
            None => Ok(Site { cockpit: Asset::Embedded(COCKPIT), consumer: Asset::Embedded(CONSUMER), wiki: Asset::Embedded(WIKI), schema: Asset::Embedded(SCHEMA), registry }),
            Some(d) => Ok(Site {
                cockpit: Asset::from_disk(d.join("cockpit/index.html"))?,
                consumer: Asset::from_disk(d.join("consumer/index.html"))?,
                wiki: Asset::from_disk(d.join("wiki/index.html"))?,
                schema: Asset::from_disk(d.join("api/schema.json"))?,
                registry,
            }),
        }
    }

    pub fn page(&self, p: Page) -> &Asset {
        match p {
            Page::Cockpit => &self.cockpit,
            Page::Consumer => &self.consumer,
            Page::Wiki => &self.wiki,
        }
    }
}
