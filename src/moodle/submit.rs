//! Changing assignment submissions and the user's publication files. Written by an AI.

use std::sync::LazyLock;

use moodle::ws::{self, Editor, PluginData};
use regex::Regex;

use super::{Moodle, check};
use crate::{
    db::UserId,
    error::{Error, Result, Service},
    uploads::{Taken, Uploads},
};

/// Moodle's editor leaves tags and `&nbsp;` behind in a cleared text.
fn blank(html: &str) -> bool {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>|&nbsp;|\s").expect("static regex"));
    NOISE.replace_all(html, "").is_empty()
}

impl Moodle {
    /// Streams the file from disk into a draft area.
    async fn upload(&self, user: UserId, draft: i64, file: &Taken) -> Result<i64> {
        self.with_token(user, |token| async move {
            let body =
                tokio::fs::File::open(&file.path).await.map_err(|e| moodle::Error::Http(format!("Upload: {e}")))?;
            self.client.upload(&token, draft, &file.name, body.into(), file.size).await
        })
        .await
    }

    /// Adds files, removes files by name and sets the online text. Saving replaces the whole submission, so the
    /// files that stay are copied into the new draft and the text is sent again when unchanged.
    pub async fn save_submission(
        &self,
        user: UserId,
        a: &ws::Assignment,
        add: &[Taken],
        remove: &[String],
        text: Option<String>,
    ) -> Result<()> {
        let (files_on, text_on) = (a.takes_files(), a.takes_text());
        if !add.is_empty() && !files_on {
            return Err(Error::bad("This assignment does not take files").of(Service::Moodle));
        }
        if text.is_some() && !text_on {
            return Err(Error::bad("This assignment does not take online text").of(Service::Moodle));
        }
        let limit = a.config("file", "maxsubmissionsizebytes").parse::<u64>().unwrap_or(0);
        if let Some(big) = add.iter().find(|t| limit > 0 && t.size > limit) {
            let detail = format!("{} is larger than the {} MB this assignment allows per file", big.name, limit >> 20);
            return Err(Error::bad(detail));
        }

        let status = self.run(user, a.course, a.cmid, &ws::SubmissionStatus { assignid: a.id }).await?;
        if !status.lastattempt.as_ref().is_some_and(|l| l.canedit.0) {
            return Err(Error::bad("This submission cannot be changed (closed, locked or already submitted)")
                .of(Service::Moodle));
        }
        let sub = status.submission().cloned().unwrap_or_default();
        let gone = |name: &str| remove.iter().any(|r| r == name) || add.iter().any(|t| t.name == name);
        let kept: Vec<&ws::FileInfo> =
            if files_on { sub.files("file").filter(|f| !gone(&f.filename)).collect() } else { vec![] };
        let new_text = if text_on { text.unwrap_or_else(|| sub.text("onlinetext").to_owned()) } else { String::new() };

        if kept.is_empty() && add.is_empty() && blank(&new_text) {
            // Moodle refuses to save an empty submission, so removing everything removes the submission.
            let userid = self.userid(user).await?;
            let out = self.run(user, a.course, a.cmid, &ws::RemoveSubmission { userid, assignid: a.id }).await?;
            return check("Remove", &out.warnings);
        }

        let mut plugindata = PluginData::default();
        if files_on {
            let draft = self.run(user, a.course, a.cmid, &ws::UnusedDraft {}).await?.itemid;
            let mut spooled = vec![];
            let copied = async {
                for f in &kept {
                    let download = self.open_file(user, &f.fileurl).await?;
                    spooled.push(self.uploads.spool(user, &f.filename, download.response.bytes_stream()).await?);
                    self.upload(user, draft, spooled.last().expect("just pushed")).await?;
                }
                for t in add {
                    self.upload(user, draft, t).await?;
                }
                Ok::<_, Error>(())
            }
            .await;
            Uploads::remove(&spooled).await;
            copied?;
            plugindata.files_filemanager = Some(draft);
        }
        if text_on {
            plugindata.onlinetext_editor = Some(Editor { text: new_text, format: 1, itemid: 0 });
        }
        let warnings = self.run(user, a.course, a.cmid, &ws::SaveSubmission { assignmentid: a.id, plugindata }).await?;
        check("Save", &warnings)
    }

    pub async fn submit_for_grading(&self, user: UserId, a: &ws::Assignment) -> Result<()> {
        let q = ws::SubmitForGrading { assignmentid: a.id, acceptsubmissionstatement: true };
        check("Submit", &self.run(user, a.course, a.cmid, &q).await?)
    }

    /// Edits the user's publication files through Moodle's upload form, since the web service has no call for
    /// it. A new file replaces an old one of the same name. Everyone in the course sees these files.
    pub async fn change_publication(&self, user: UserId, cmid: i64, add: &[Taken], remove: &[String]) -> Result<()> {
        let (web, form) = self.web(user, |w| async move { Ok((w.clone(), w.upload_form(cmid).await?)) }).await?;
        let sizes: Vec<(&str, u64)> = add.iter().map(|t| (t.name.as_str(), t.size)).collect();
        for name in form.plan(&sizes, remove)? {
            web.delete_draft_file(&form, &name).await?;
        }
        for t in add {
            self.upload(user, form.item_id, t).await?;
        }
        Ok(web.save(&form).await?)
    }
}
