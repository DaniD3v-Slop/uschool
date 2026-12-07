//! Teams assignments through the Assignments backend (Graph's edu API with student rights), and turning in
//! (AI-written).

use std::{collections::HashMap, sync::LazyLock};

use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt};
use percent_encoding::utf8_percent_encode;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;
use utoipa::ToSchema;

use super::{COMPONENT, Capped, Microsoft, check, show, teams::DRIVE_ID, text};
use crate::{
    cache,
    error::{Error, Result, Service},
    file::FileId,
    mcp::text::plain,
    tasks::{CourseRef, Task, TaskState, TaskText},
};

const FILE_RESOURCE: &str = "#microsoft.education.assignments.api.educationFileResource";
/// Upload session chunks have to be multiples of 320 KiB.
const CHUNK: usize = 5 * 1024 * 1024;

static DRIVE_ITEM: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^drives/([^/]+)/items/([^/]+)$").expect("static regex"));

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::Assignment)]
pub struct Assignment {
    pub id: String,
    pub class_id: String,
    pub class_name: String,
    pub title: String,
    pub due: Option<String>,
    pub closes: Option<String>,
    pub assigned: Option<String>,
    pub done: bool,
    pub status: Option<String>,
    pub points: Option<f64>,
    pub web_url: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = microsoft::AssignmentDetail)]
pub struct Detail {
    #[serde(flatten)]
    pub assignment: Assignment,
    pub instructions: String,
    pub resources: Vec<Resource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission: Option<Submission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_edit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_undo: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late_allowed: Option<bool>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::Submission)]
pub struct Submission {
    pub id: String,
    pub status: Option<String>,
    pub submitted: Option<String>,
    pub returned: Option<String>,
    pub resources: Vec<Resource>,
    pub feedback: Vec<String>,
    pub points: Option<f64>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[schema(as = microsoft::Resource)]
pub struct Resource {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    /// A Graph file, opened at `/api/v1/files/{file}`.
    pub file: Option<String>,
    /// Any other link.
    pub url: Option<String>,
}

fn string(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or(true)
}

fn values(v: &Value) -> &[Value] {
    v["value"].as_array().map(Vec::as_slice).unwrap_or_default()
}

impl Microsoft {
    /// `{graph}drives/{drive}/items/{item}` with checked ids, or None.
    pub fn drive_item(&self, url: &str) -> Option<(String, String)> {
        let rest = url.strip_prefix(self.up.graph.as_str())?;
        let caps = DRIVE_ITEM.captures(rest)?;
        let (drive, item) = (&caps[1], &caps[2]);
        (DRIVE_ID.is_match(drive) && DRIVE_ID.is_match(item)).then(|| (drive.to_owned(), item.to_owned()))
    }

    fn resource(&self, r: &Value) -> Resource {
        let res = &r["resource"];
        let mut url =
            text(&res["link"]).or_else(|| text(&res["fileUrl"])).or_else(|| text(&r["webUrl"])).map(str::to_owned);
        let file = url.as_deref().and_then(|u| self.drive_item(u)).map(|(drive, item)| FileId::drive(&drive, &item));
        if file.is_some() {
            url = None;
        }
        Resource {
            id: string(&r["id"]),
            name: res["displayName"].as_str().unwrap_or_default().to_owned(),
            kind: res["@odata.type"].as_str().unwrap_or_default().rsplit('.').next().unwrap_or_default().to_owned(),
            file,
            url,
        }
    }

    async fn class_names(&self) -> Result<HashMap<String, String>> {
        Ok(self.teams().await?.into_iter().map(|t| (t.id, t.name)).collect())
    }

    async fn edu_json(&self, segments: &[&str], query: &str) -> Result<Value> {
        let url = super::join(&self.up.assignments, segments, Some(query));
        let req = self.bearer(Method::GET, url).await?.header("prefer", super::NEW_ENUMS);
        super::check(req.send().await?).await?.json_capped().await
    }

    /// The own assignments of every class, with the own submission's status, and the class names.
    async fn work(&self) -> Result<(HashMap<String, String>, Value)> {
        let this = self.arc();
        let work = self.cache.get(self.user, &cache::ASSIGNMENTS, "", async move {
            this.edu_json(&["me", "work"], "$top=200&$expand=submissions($select=status)").await
        });
        tokio::try_join!(self.class_names(), work)
    }

    pub async fn assignments(&self) -> Result<Vec<Assignment>> {
        let (classes, work) = self.work().await?;
        let mut out: Vec<Assignment> = values(&work).iter().map(|a| assignment(a, &classes)).collect();
        out.sort_by(|a, b| a.due.as_deref().unwrap_or("9999").cmp(b.due.as_deref().unwrap_or("9999")));
        Ok(out)
    }

    pub async fn tasks(&self) -> Result<Vec<Task>> {
        let (classes, work) = self.work().await?;
        Ok(values(&work).iter().map(|a| task(a, &classes)).collect())
    }

    /// The own assignments with their instructions as text.
    /// Every own assignment, without instructions: the list leaves them out.
    pub async fn task_texts(&self) -> Result<Vec<TaskText>> {
        let (teams, work) = tokio::try_join!(self.teams(), self.edu_json(&["me", "work"], "$top=200"))?;
        let classes: HashMap<String, String> = teams.into_iter().map(|t| (t.id, t.original)).collect();
        Ok(values(&work)
            .iter()
            .map(|a| {
                let t = task(a, &classes);
                TaskText {
                    id: t.id,
                    course: t.course.id,
                    course_name: t.course.name,
                    title: t.original,
                    text: None,
                    modified: string(&a["lastModifiedDateTime"]),
                }
            })
            .collect())
    }

    /// The instructions of an assignment of [`Self::task_texts`].
    pub async fn instructions(&self, task: &str) -> Result<String> {
        let (class, id) = task.strip_prefix("teams:").and_then(|t| t.split_once(':')).ok_or_else(Error::bad_id)?;
        let a = self.edu_json(&["classes", class, "assignments", id], "$select=instructions").await?;
        Ok(plain(a["instructions"]["content"].as_str().unwrap_or_default()))
    }

    pub async fn assignment(&self, class: &str, id: &str) -> Result<Detail> {
        let (this, class_, id_) = (self.arc(), class.to_owned(), id.to_owned());
        let fetch = async move { this.fetch_assignment(&class_, &id_).await };
        self.cache.get(self.user, &cache::ASSIGNMENT, &format!("{class}:{id}"), fetch).await
    }

    /// Drops the stored assignment after the user changed it, and the list that shows its status.
    async fn changed(&self, class: &str, id: &str) -> Result<()> {
        self.cache.drop_key(self.user, &cache::ASSIGNMENT, &format!("{class}:{id}")).await?;
        self.cache.drop_key(self.user, &cache::ASSIGNMENTS, "").await
    }

    async fn fetch_assignment(&self, class: &str, id: &str) -> Result<Detail> {
        let path = ["classes", class, "assignments", id];
        let subs_path = ["classes", class, "assignments", id, "submissions"];
        let (classes, mut a, subs) = tokio::try_join!(
            self.class_names(),
            self.edu_json(&path, "$expand=resources"),
            self.edu_json(&subs_path, "$expand=resources,submittedResources,outcomes"),
        )?;
        a["submissions"] = Value::Array(values(&subs).to_vec());

        let sub = values(&subs).first();
        let outcomes = sub.and_then(|s| s["outcomes"].as_array()).map(Vec::as_slice).unwrap_or_default();
        let status = sub.and_then(|s| s["status"].as_str());
        Ok(Detail {
            assignment: assignment(&a, &classes),
            instructions: a["instructions"]["content"].as_str().unwrap_or_default().to_owned(),
            resources: a["resources"].as_array().into_iter().flatten().map(|r| self.resource(r)).collect(),
            submission: sub.map(|s| Submission {
                id: s["id"].as_str().unwrap_or_default().to_owned(),
                status: string(&s["status"]),
                submitted: string(&s["submittedDateTime"]),
                returned: string(&s["returnedDateTime"]),
                resources: s["resources"].as_array().into_iter().flatten().map(|r| self.resource(r)).collect(),
                feedback: outcomes.iter().filter_map(|o| string(&o["feedback"]["text"]["content"])).collect(),
                points: outcomes.iter().find(|o| o["points"].is_object()).and_then(|o| o["points"]["points"].as_f64()),
            }),
            can_edit: sub.map(|_| {
                matches!(status, Some("working" | "returned" | "reassigned"))
                    && flag(&a["allowStudentsToAddResourcesToSubmission"])
            }),
            can_undo: sub.map(|_| status == Some("submitted") && flag(&a["allowStudentsToUndoTurnIn"])),
            late_allowed: sub.map(|_| flag(&a["allowLateSubmissions"])),
        })
    }

    async fn my_submission(&self, class: &str, id: &str) -> Result<Value> {
        let subs: Value = self
            .edu(Method::GET, &["classes", class, "assignments", id, "submissions"], None)
            .await?
            .json_capped()
            .await?;
        values(&subs).first().cloned().ok_or_else(|| Error::upstream(Service::Microsoft, 404, "no submission"))
    }

    /// Streams a file into the submission folder (a Graph upload session) and attaches it to the own work.
    pub async fn upload<S, E>(&self, class: &str, id: &str, name: &str, size: u64, mut body: S) -> Result<Resource>
    where
        S: Stream<Item = Result<Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let sub = self.my_submission(class, id).await?;
        let sid = sub["id"].as_str().unwrap_or_default().to_owned();
        let base = ["classes", class, "assignments", id, "submissions", &sid];
        let mut folder = string(&sub["resourcesFolderUrl"]);
        if folder.is_none() {
            self.edu(Method::POST, &[&base[..], &["setUpResourcesFolder"]].concat(), Some(json!({}))).await?;
            folder = string(&self.my_submission(class, id).await?["resourcesFolderUrl"]);
        }
        let Some(folder) = folder.filter(|f| f.starts_with(&self.drives_prefix())) else {
            return Err(Error::upstream(Service::Microsoft, 502, "no submission folder"));
        };

        let session = format!("{folder}:/{}:/createUploadSession", utf8_percent_encode(name, COMPONENT));
        let session =
            Url::parse(&session).map_err(|_| Error::upstream(Service::Microsoft, 502, "bad submission folder"))?;
        let res = self.bearer(Method::POST, session).await?;
        let res =
            check(res.json(&json!({"item": {"@microsoft.graph.conflictBehavior": "rename"}})).send().await?).await?;
        let upload: Value = res.json_capped().await?;
        let Some(upload_url) = upload["uploadUrl"].as_str().and_then(|u| Url::parse(u).ok()) else {
            return Err(Error::upstream(Service::Microsoft, 502, "no upload URL"));
        };

        // The upload URL is pre-authenticated: no bearer token goes there.
        let put = |data: Bytes, start: u64| {
            let range = format!("bytes {start}-{}/{size}", start + data.len() as u64 - 1);
            self.http.put(upload_url.clone()).header("Content-Range", range).body(data).send()
        };
        let sending = async {
            let mut sent = 0u64;
            let mut buf = BytesMut::with_capacity(CHUNK);
            let mut last = None;
            while let Some(part) = body.next().await {
                let part = part.map_err(|e| Error::bad(format!("upload aborted: {e}")))?;
                if sent + (buf.len() + part.len()) as u64 > size {
                    return Err(Error::upstream(Service::Microsoft, 400, "size mismatch"));
                }
                buf.extend_from_slice(&part);
                while buf.len() >= CHUNK {
                    let chunk = buf.split_to(CHUNK).freeze();
                    let len = chunk.len() as u64;
                    last = Some(check(put(chunk, sent).await?).await?);
                    sent += len;
                }
            }
            if sent + buf.len() as u64 != size {
                return Err(Error::upstream(Service::Microsoft, 400, "size mismatch"));
            }
            if !buf.is_empty() {
                last = Some(check(put(buf.freeze(), sent).await?).await?);
            }
            Ok(last)
        };
        // Any failure drops the upload session, or its parts stay in OneDrive until the session expires.
        let last = match sending.await {
            Ok(last) => last,
            Err(e) => {
                let _ = self.http.delete(upload_url.clone()).send().await;
                return Err(e);
            }
        };

        let item: Value = last.ok_or_else(|| Error::bad("Empty file"))?.json_capped().await?;
        let (Some(drive), Some(item_id)) = (item["parentReference"]["driveId"].as_str(), item["id"].as_str()) else {
            return Err(Error::upstream(Service::Microsoft, 502, "upload answered without an item"));
        };
        let resource = json!({"resource": {
            "@odata.type": FILE_RESOURCE,
            "displayName": item["name"],
            "fileUrl": self.graph_url(&["drives", drive, "items", item_id], None).as_str(),
        }});
        let res = self.edu(Method::POST, &[&base[..], &["resources"]].concat(), Some(resource)).await;
        self.changed(class, id).await?;
        Ok(self.resource(&res?.json_capped().await?))
    }

    pub async fn remove_file(&self, class: &str, id: &str, resource: &str) -> Result<()> {
        let sub = self.my_submission(class, id).await?;
        let sid = sub["id"].as_str().unwrap_or_default();
        let res = self
            .edu(
                Method::DELETE,
                &["classes", class, "assignments", id, "submissions", sid, "resources", resource],
                None,
            )
            .await;
        self.changed(class, id).await?;
        res.map(drop)
    }

    pub async fn turn_in(&self, class: &str, id: &str, undo: bool) -> Result<()> {
        let sub = self.my_submission(class, id).await?;
        let sid = sub["id"].as_str().unwrap_or_default();
        let action = if undo { "unsubmit" } else { "submit" };
        let res =
            self.edu(Method::POST, &["classes", class, "assignments", id, "submissions", sid, action], None).await;
        self.changed(class, id).await?;
        res.map(drop)
    }

    /// The SharePoint page of a Graph drive item (how assignment files are stored).
    pub async fn web_url(&self, drive: &str, item: &str) -> Result<Url> {
        let d: Value = self.graph(self.graph_url(&["drives", drive, "items", item], Some("$select=webUrl"))).await?;
        d["webUrl"]
            .as_str()
            .and_then(|u| Url::parse(u).ok())
            .filter(|u| u.scheme() == "https")
            .ok_or_else(|| Error::upstream(Service::Microsoft, 502, "no web URL"))
    }
}

fn task(a: &Value, classes: &HashMap<String, String>) -> Task {
    let class = a["classId"].as_str().unwrap_or_default();
    let submission = a["submissions"].as_array().and_then(|s| s.first()).and_then(|s| s["status"].as_str());
    let state = match submission {
        Some("submitted") => TaskState::Submitted,
        Some("returned" | "excused") => TaskState::Returned,
        Some(_) => TaskState::Open,
        None if a["isCompleted"].as_bool() == Some(true) => TaskState::Submitted,
        None => TaskState::Open,
    };
    let title = a["displayName"].as_str().unwrap_or_default().to_owned();
    Task {
        id: format!("teams:{class}:{}", show(&a["id"])),
        source: Service::Microsoft,
        original: title.clone(),
        title,
        hidden: false,
        course: CourseRef { id: format!("teams:{class}"), name: classes.get(class).cloned().unwrap_or_default() },
        due: string(&a["dueDateTime"]),
        closes: string(&a["closeDateTime"]),
        state,
        max_points: a["grading"]["maxPoints"].as_f64(),
    }
}

fn assignment(a: &Value, classes: &HashMap<String, String>) -> Assignment {
    let class_id = a["classId"].as_str().unwrap_or_default().to_owned();
    // Per student the own submission decides; the assignment flags are the teacher's view.
    let done = match a["submissions"].as_array() {
        Some(subs) => subs.iter().any(|s| matches!(s["status"].as_str(), Some("submitted" | "returned"))),
        None => a["isCompleted"].as_bool().unwrap_or(false),
    };
    Assignment {
        id: show(&a["id"]),
        class_name: classes.get(&class_id).cloned().unwrap_or_default(),
        class_id,
        title: a["displayName"].as_str().unwrap_or_default().to_owned(),
        due: string(&a["dueDateTime"]),
        closes: string(&a["closeDateTime"]),
        assigned: string(&a["assignedDateTime"]),
        done,
        status: string(&a["status"]),
        points: a["grading"]["maxPoints"].as_f64(),
        web_url: string(&a["webUrl"]),
    }
}
