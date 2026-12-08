//! Class teams with their channels, and the channel file libraries on SharePoint (AI-written).

use std::sync::{Arc, LazyLock};

use futures_util::{StreamExt, stream};
use regex::Regex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use super::{Microsoft, check};
use crate::{
    cache,
    error::{Error, Result, Service},
    file::FileId,
    prefs::{Kind, Prefs},
};

/// Drive and item ids as Graph hands them out.
pub static DRIVE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9!_\-]{1,200}$").expect("static regex"));

/// Office formats Graph converts to PDF, so they open in the browser without SharePoint.
const TO_PDF: [&str; 12] = ["doc", "docx", "ppt", "pptx", "pps", "ppsx", "xls", "xlsx", "odt", "odp", "ods", "rtf"];
const INLINE: [&str; 5] = ["application/pdf", "image/", "text/plain", "video/", "audio/"];

#[derive(Serialize, Deserialize)]
pub struct RawTeam {
    id: String,
    name: String,
    channels: Vec<(String, String)>,
}

/// A team or channel as shown: `name` is the own display name (prefs), `original` Microsoft's.
#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::Team)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub original: String,
    pub hidden: bool,
    /// A team's channels; a channel has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(no_recursion)]
    pub channels: Option<Vec<Team>>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::Item)]
pub struct Item {
    /// The file id: `/api/v1/files/{id}` opens a file, `/api/v1/files/{id}/children` lists a folder.
    pub id: String,
    pub name: String,
    pub folder: bool,
    pub count: Option<u64>,
    pub size: Option<u64>,
    pub modified: Option<String>,
    pub web_url: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::ChannelFolder)]
pub struct ChannelFolder {
    pub id: String,
    pub name: String,
    pub web_url: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Serialize, ToSchema)]
#[schema(as = microsoft::Folder)]
pub struct Folder {
    pub items: Vec<Item>,
}

pub struct Download {
    pub name: String,
    pub mime: String,
    pub inline: bool,
    pub body: reqwest::Response,
}

#[derive(Deserialize)]
struct List<T> {
    #[serde(default = "Vec::new")]
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
}

/// A file of a team's library that is new, changed or gone since the last page.
pub struct Change {
    /// The file id.
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: Option<u64>,
    pub modified: Option<String>,
    /// Who put it up.
    pub author: Option<String>,
    /// Changes with the content: Graph's content hash, else the time and size.
    pub version: String,
    pub gone: bool,
}

/// A page of changes; `next` continues it, `done` (the last page) is where the next sync starts.
pub struct Changes {
    pub items: Vec<Change>,
    pub next: Option<String>,
    pub done: Option<String>,
}

#[derive(Deserialize)]
struct Delta {
    #[serde(default)]
    value: Vec<RawChange>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
    #[serde(rename = "@odata.deltaLink")]
    done: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawChange {
    id: String,
    #[serde(default)]
    name: String,
    size: Option<u64>,
    last_modified_date_time: Option<String>,
    created_by: Option<Value>,
    file: Option<Value>,
    deleted: Option<Value>,
}

#[derive(Deserialize)]
struct Named {
    id: String,
    #[serde(rename = "displayName", default)]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawItem {
    id: String,
    #[serde(default)]
    name: String,
    folder: Option<Value>,
    size: Option<u64>,
    last_modified_date_time: Option<String>,
    web_url: Option<String>,
}

impl Item {
    fn new(drive: &str, x: RawItem) -> Self {
        Self {
            count: x.folder.as_ref().and_then(|f| f["childCount"].as_u64()),
            folder: x.folder.is_some(),
            id: FileId::drive(drive, &x.id),
            name: x.name,
            size: x.size,
            modified: x.last_modified_date_time,
            web_url: x.web_url,
        }
    }
}

impl Team {
    pub fn channels(&self) -> &[Team] {
        self.channels.as_deref().unwrap_or_default()
    }
}

/// `key` is the item's id in the prefs: a team's is its course id.
fn shown(prefs: &Prefs, (kind, key): (Kind, &str), id: &str, name: &str, channels: Option<Vec<Team>>) -> Team {
    Team {
        id: id.to_owned(),
        name: prefs.name(kind, key, name),
        original: name.to_owned(),
        hidden: prefs.hidden(kind, key),
        channels,
    }
}

impl Microsoft {
    /// Teams with channels in the own order, else teams by shown name and channels in Microsoft's order with General
    /// first. Microsoft's list is cached 10 minutes; prefs apply at once.
    pub async fn teams(&self) -> Result<Vec<Team>> {
        let raw = self.teams_raw().await?;
        let prefs = Prefs::load(&self.db, self.user).await?;
        let mut out: Vec<Team> = raw
            .iter()
            .map(|t| {
                let mut channels: Vec<Team> =
                    t.channels.iter().map(|(id, name)| shown(&prefs, (Kind::Channel, id), id, name, None)).collect();
                // the first shown channel is the team's default: General until the user moves another one up
                channels.sort_by_key(|c| !matches!(c.original.as_str(), "General" | "Allgemein"));
                prefs.sort(Kind::Channel, &mut channels, |c| c.id.clone());
                shown(&prefs, (Kind::Course, &format!("teams:{}", t.id)), &t.id, &t.name, Some(channels))
            })
            .collect();
        out.sort_by_cached_key(|t| t.name.to_lowercase());
        prefs.sort(Kind::Course, &mut out, |t| format!("teams:{}", t.id));
        Ok(out)
    }

    async fn teams_raw(&self) -> Result<Arc<Vec<RawTeam>>> {
        let this = self.arc();
        Ok(Arc::new(self.cache.get(self.user, &cache::TEAMS, "", async move { this.fetch_teams().await }).await?))
    }

    async fn fetch_teams(&self) -> Result<Vec<RawTeam>> {
        let url = self.graph_url(&["me", "joinedTeams"], Some("$select=id,displayName,description"));
        let teams: List<Named> = self.graph(url).await?;
        let raw: Vec<RawTeam> = stream::iter(teams.value)
            .map(|t| async move {
                let url = self.graph_url(&["teams", &t.id, "channels"], Some("$select=id,displayName,membershipType"));
                let channels = match self.graph::<List<Named>>(url).await {
                    Ok(list) => list.value.into_iter().map(|c| (c.id, c.name)).collect(),
                    Err(Error::Upstream { .. }) => vec![],
                    Err(e) => return Err(e),
                };
                Ok(RawTeam { id: t.id, name: t.name, channels })
            })
            .buffered(4)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_>>()?;

        Ok(raw)
    }

    pub async fn channel_folder(&self, team: &str, channel: &str) -> Result<ChannelFolder> {
        let f: Value = self.graph(self.graph_url(&["teams", team, "channels", channel, "filesFolder"], None)).await?;
        let (Some(drive), Some(id)) = (f["parentReference"]["driveId"].as_str(), f["id"].as_str()) else {
            return Err(Error::upstream(Service::Microsoft, 502, "channel has no files folder"));
        };
        Ok(ChannelFolder {
            items: self.folder(drive, id).await?.items,
            id: FileId::drive(drive, id),
            name: f["name"].as_str().unwrap_or_default().to_owned(),
            web_url: f["webUrl"].as_str().map(str::to_owned),
        })
    }

    /// A folder's children, folders first. Callers check ids against `DRIVE_ID`.
    pub async fn folder(&self, drive: &str, item: &str) -> Result<Folder> {
        let query = "$top=500&$select=id,name,size,lastModifiedDateTime,webUrl,folder,file";
        let mut url = Some(self.graph_url(&["drives", drive, "items", item, "children"], Some(query)));
        let mut items: Vec<Item> = vec![];
        while let Some(u) = url {
            let page: List<RawItem> = self.graph(u).await?;
            items.extend(page.value.into_iter().map(|x| Item::new(drive, x)));
            url = page.next.filter(|n| n.starts_with(self.up.graph.as_str())).and_then(|n| n.parse().ok());
        }
        items.sort_by_cached_key(|i| (!i.folder, i.name.to_lowercase()));
        Ok(Folder { items })
    }

    /// The id of the team's file library, which holds every standard channel's files.
    pub async fn team_drive(&self, team: &str) -> Result<String> {
        let d: Named = self.graph(self.graph_url(&["groups", team, "drive"], Some("$select=id"))).await?;
        DRIVE_ID.is_match(&d.id).then_some(d.id).ok_or_else(|| Error::upstream(Service::Microsoft, 502, "bad drive id"))
    }

    /// A page of the library's changes after `link` (a `next` or `done` of an earlier page), or of all its files
    /// without. Folders are left out; a gone item may have been one.
    pub async fn changes(&self, drive: &str, link: Option<&str>) -> Result<Changes> {
        let url = match link {
            // The link goes out with the token: only to Graph.
            Some(l) if l.starts_with(self.up.graph.as_str()) => {
                l.parse().map_err(|_| Error::upstream(Service::Microsoft, 502, "bad delta link"))?
            }
            Some(_) => return Err(Error::upstream(Service::Microsoft, 502, "delta link leaves Graph")),
            None => {
                let query = "$select=id,name,size,lastModifiedDateTime,createdBy,file,folder,deleted";
                self.graph_url(&["drives", drive, "root", "delta"], Some(query))
            }
        };
        let page: Delta = self.graph(url).await?;
        let items = page
            .value
            .into_iter()
            .filter(|x| x.file.is_some() || x.deleted.is_some())
            .map(|x| {
                let hash = x.file.as_ref().and_then(|f| f["hashes"]["quickXorHash"].as_str());
                let modified = x.last_modified_date_time;
                Change {
                    version: match hash {
                        Some(h) => format!("qxh:{h}"),
                        None => format!("{}:{}", modified.as_deref().unwrap_or(""), x.size.unwrap_or(0)),
                    },
                    mime: x.file.as_ref().and_then(|f| super::text(&f["mimeType"])).unwrap_or_default().to_owned(),
                    id: FileId::drive(drive, &x.id),
                    name: x.name,
                    size: x.size,
                    modified,
                    author: x
                        .created_by
                        .as_ref()
                        .and_then(|b| super::text(&b["user"]["displayName"]))
                        .map(str::to_owned),
                    gone: x.deleted.is_some(),
                }
            })
            .collect();
        Ok(Changes { items, next: page.next, done: page.done })
    }

    /// A file for viewing in the browser, streamed. Office files come converted to PDF.
    pub async fn download(&self, drive: &str, item: &str) -> Result<Download> {
        let meta: Value =
            self.graph(self.graph_url(&["drives", drive, "items", item], Some("$select=name,file"))).await?;
        let mut name = meta["name"].as_str().unwrap_or("file").to_owned();
        let mut mime = super::text(&meta["file"]["mimeType"]).unwrap_or("application/octet-stream").to_owned();
        let mut query = None;
        if let Some((stem, ext)) = name.rsplit_once('.')
            && TO_PDF.contains(&ext.to_lowercase().as_str())
        {
            query = Some("format=pdf");
            name = format!("{stem}.pdf");
            mime = "application/pdf".to_owned();
        }

        let url = self.graph_url(&["drives", drive, "items", item, "content"], query);
        let req = self.bearer(Method::GET, url).await?;
        let body = check(req.send().await?).await.map_err(|e| match e {
            Error::Upstream { status, .. } => Error::upstream(Service::Microsoft, status, "download failed"),
            e => e,
        })?;
        // SVG can carry scripts: never rendered on our origin.
        let inline = INLINE.iter().any(|p| mime.starts_with(p)) && !mime.contains("svg");
        Ok(Download { name, mime, inline, body })
    }
}
