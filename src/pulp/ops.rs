//! Typed Pulp operations shared by the TUI and the workflow services. Every mutation
//! that Pulp runs as a task is awaited here with adaptive polling.

use super::caps::Capabilities;
use super::client::{Mutation, Page, PulpClient, PulpError, Result, jitter, retryable};
use super::models::*;
use super::{deb, file, rpm};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncReadExt;

/// Callback for task progress (the TUI forwards these to the Task Center).
pub type OnTask<'a> = &'a (dyn Fn(&Task) + Send + Sync);

pub fn no_progress(_: &Task) {}

/// How long `wait_task` and `wait_task_group` keep polling through transient read errors (each GET is also retried by the client).
const POLL_OUTAGE: Duration = Duration::from_secs(120);

/// Poll a task until it reaches a final state. The interval grows while nothing changes
/// and resets on progress, so long tasks cost few requests. Only `completed` is done: a failed,
/// canceled or skipped task (it did not run) gives `TaskFailed`. A task that cannot be read
/// gives `TaskUnknown`, never `TaskFailed`: it may still run.
pub async fn wait_task(c: &PulpClient, href: &str, on: OnTask<'_>) -> Result<Task> {
    let (min, max) = c.poll();
    let mut interval = min;
    let mut last: Option<Task> = None;
    let mut failing: Option<std::time::Instant> = None;
    loop {
        let t: Task = match c.get(href, &[]).await {
            Ok(t) => t,
            Err(e) if retryable(&e) && failing.get_or_insert_with(std::time::Instant::now).elapsed() < POLL_OUTAGE => {
                tokio::time::sleep(max).await;
                continue;
            }
            Err(e) => return Err(PulpError::TaskUnknown { href: href.into(), message: e.to_string() }),
        };
        failing = None;
        let changed = last.as_ref() != Some(&t);
        if changed {
            on(&t);
        }
        if t.is_final() {
            return match t.state.as_str() {
                "completed" => Ok(t),
                _ => {
                    Err(PulpError::TaskFailed { href: href.into(), message: t.error_message().unwrap_or_default(), state: t.state.clone() })
                }
            };
        }
        interval = if changed && last.is_some() { min } else { (interval * 3 / 2).min(max) };
        last = Some(t);
        tokio::time::sleep(Duration::from_millis(jitter(interval.as_millis() as u64, 20))).await;
    }
}

/// GET a task for the Task Center; a task group (native replication) comes as one task.
pub async fn get_task(c: &PulpClient, href: &str) -> Result<Task> {
    if href.contains("/task-groups/") {
        return Ok(c.get::<TaskGroup>(href, &[]).await?.as_task());
    }
    c.get(href, &[]).await
}

/// Await whatever a mutation returned. Returns the finished task when there was one.
/// A task group is done only when every task completed; else the error is its `group_report`.
pub async fn settle(c: &PulpClient, m: Mutation, on: OnTask<'_>) -> Result<Option<Task>> {
    match m {
        Mutation::Task(h) => wait_task(c, &h, on).await.map(Some),
        Mutation::TaskGroup(g) => match group_report(c, &g, &|_| {}).await? {
            (group, _) if group.outcome() == "completed" => Ok(None),
            (group, lines) => Err(PulpError::TaskFailed { href: g, state: group.outcome().into(), message: lines.join("\n") }),
        },
        _ => Ok(None),
    }
}

/// Poll a task group until it is final. When the server never sets a completion flag,
/// an idle group whose counts stay unchanged for three polls is treated as final.
pub async fn wait_task_group(c: &PulpClient, href: &str, on: &(dyn Fn(&TaskGroup) + Send + Sync)) -> Result<TaskGroup> {
    let (min, max) = c.poll();
    let mut interval = min;
    let mut stable = 0;
    let mut last = None;
    let mut failing: Option<std::time::Instant> = None;
    loop {
        let g: TaskGroup = match c.get(href, &[]).await {
            Ok(g) => g,
            Err(e) if retryable(&e) && failing.get_or_insert_with(std::time::Instant::now).elapsed() < POLL_OUTAGE => {
                tokio::time::sleep(max).await;
                continue;
            }
            Err(e) => return Err(e),
        };
        failing = None;
        on(&g);
        let key = (g.active(), g.done());
        stable = if g.active() == 0 && g.done() > 0 && last == Some(key) { stable + 1 } else { 0 };
        if g.is_final() || stable >= 3 {
            return Ok(g);
        }
        last = Some(key);
        interval = (interval * 3 / 2).min(max);
        tokio::time::sleep(Duration::from_millis(jitter(interval.as_millis() as u64, 20))).await;
    }
}

/// Wait for task group `g`, then its description and counts, and one line per task (a failed one with its error).
pub async fn group_report(c: &PulpClient, g: &str, on: &(dyn Fn(&TaskGroup) + Send + Sync)) -> Result<(TaskGroup, Vec<String>)> {
    let group = wait_task_group(c, g, on).await?;
    let mut lines = vec![format!("{} ({})", group.description, g), group.counts(), String::new()];
    for t in &group.tasks {
        let name = t["name"].as_str().unwrap_or_default().rsplit('.').next().unwrap_or_default().to_string();
        let mut line = format!("  {:<10} {name}  {}", t["state"].as_str().unwrap_or_default(), t["pulp_href"].as_str().unwrap_or_default());
        if t["state"] == "failed"
            && let Some(h) = t["pulp_href"].as_str()
            && let Ok(full) = c.get::<Task>(h, &[]).await
        {
            line.push_str(&format!("\n      error: {}", full.error_message().unwrap_or_default()));
        }
        lines.push(line);
    }
    Ok((group, lines))
}

/// The import field of export file `file`: its TOC (`-toc.json`) is `toc`, the `.tar` of an export without chunks `path`.
pub fn import_field(file: &str) -> &'static str {
    if file.ends_with(".json") { "toc" } else { "path" }
}

/// `import-check/` of an export file (`import_field`) and a mapping: whether every checked value is valid, and one
/// line per value and message.
pub async fn import_check(c: &PulpClient, file: &str, mapping: &Value) -> Result<(bool, Vec<String>)> {
    let field = import_field(file);
    let body = json!({ field: file, "repo_mapping": mapping.to_string() });
    let Mutation::Object(v) = c.post(&c.api("importers/core/pulp/import-check/"), &body).await? else {
        return Err(PulpError::Decode("import-check returned no evaluation".into()));
    };
    let (mut ok, mut lines) = (true, vec![]);
    for k in [field, "repo_mapping"] {
        let valid = v[k]["is_valid"] == true;
        ok &= valid;
        lines.push(format!("{k}: {}", if valid { "valid" } else { "NOT valid" }));
        lines.extend(v[k]["messages"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|m| format!("  {m}")));
    }
    Ok((ok, lines))
}

/// Import the Pulp export of `file` (`import_field`) with `importer` (a task group), as `group_report`.
pub async fn pulp_import(
    c: &PulpClient,
    importer: &str,
    file: &str,
    on: &(dyn Fn(&TaskGroup) + Send + Sync),
) -> Result<(TaskGroup, Vec<String>)> {
    let Mutation::TaskGroup(g) = c.post(&format!("{importer}imports/"), &json!({ import_field(file): file })).await? else {
        return Err(PulpError::Decode("the import returned no task group".into()));
    };
    group_report(c, &g, on).await
}

/// Href of the object a mutation created: synchronous object or task's created resource.
pub fn created_href(m_obj: Option<&Value>, task: Option<&Task>, needle: &str) -> Result<String> {
    if let Some(h) = m_obj.and_then(|o| o["pulp_href"].as_str()) {
        return Ok(h.into());
    }
    task.and_then(|t| t.created_matching(needle))
        .ok_or_else(|| PulpError::Decode(format!("server did not report a created {needle} resource")))
}

/// POST and await; returns the href of the created object.
pub async fn create(c: &PulpClient, collection: &str, body: &Value, needle: &str, on: OnTask<'_>) -> Result<String> {
    let m = c.post(collection, body).await?;
    let obj = if let Mutation::Object(o) = &m { Some(o.clone()) } else { None };
    let task = settle(c, m, on).await?;
    created_href(obj.as_ref(), task.as_ref(), needle)
}

/// All distributions of a type. Callers match bindings client-side: the list has no `publication` filter.
pub async fn distributions(c: &PulpClient, t: RepoType) -> Result<Vec<Distribution>> {
    c.list_all(&c.api(t.distributions()), &[], 100_000).await
}

/// Content guard href -> names of the distributions (all types) that use it. `distributions/` has no guard filter.
pub async fn guarded_distributions(c: &PulpClient) -> Result<BTreeMap<String, Vec<String>>> {
    let q = [("fields", "name,content_guard".to_string()), ("ordering", "name".into())];
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in c.list_all::<Value>(&c.api("distributions/"), &q, 100_000).await? {
        if let (Some(g), Some(n)) = (d["content_guard"].as_str(), d["name"].as_str()) {
            by.entry(g.into()).or_default().push(n.into());
        }
    }
    Ok(by)
}

/// `/…/repositories/rpm/rpm/<id>/versions/3/` -> repository href.
pub fn repo_of_version(v: &str) -> String {
    v.split("versions/").next().unwrap_or(v).to_string()
}

/// `/…/versions/3/` -> 3.
pub fn version_number(v: &str) -> u64 {
    v.trim_end_matches('/').rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Last path segment of an href (short id for display).
pub fn short(href: &str) -> String {
    let t = href.trim_end_matches('/');
    match t.rsplit_once("/versions/") {
        Some((repo, n)) => format!("{}@v{n}", repo.rsplit('/').next().unwrap_or_default().chars().take(8).collect::<String>()),
        None => t.rsplit('/').next().unwrap_or_default().chars().take(13).collect(),
    }
}

/// The distributions that make Pulp refuse to delete `version`, each with the reason: pulpcore
/// `Repository.protected_versions`. `pubs`: the publications of its repository (the list has only
/// complete ones). File, RPM and Deb distributions serve from publications.
pub fn protecting<'a>(version: &str, pubs: &[Publication], ds: &'a [Distribution]) -> Vec<(&'a Distribution, &'static str)> {
    let repo = repo_of_version(version);
    let newest = pubs.iter().filter_map(|p| p.repository_version.as_deref()).max_by_key(|v| version_number(v));
    let own: Vec<&Publication> = pubs.iter().filter(|p| p.repository_version.as_deref() == Some(version)).collect();
    let reason = |d: &Distribution| {
        let follows = d.repository.as_deref() == Some(repo.as_str());
        if d.repository_version.as_deref() == Some(version) {
            Some("pinned to this version")
        } else if own.iter().any(|p| d.publication.as_ref() == Some(&p.pulp_href)) {
            Some("pinned to a publication of this version")
        } else if follows && d.checkpoint && own.iter().any(|p| p.checkpoint) {
            Some("checkpoint distribution; this version has a checkpoint publication")
        } else if follows && !d.checkpoint && newest == Some(version) {
            Some("follows the repository; this is its newest published version")
        } else {
            None
        }
    };
    ds.iter().filter_map(|d| reason(d).map(|why| (d, why))).collect()
}

/// The publications of `version` (Pulp deletes them with it) and the distributions that protect it.
/// Deb also has verbatim publications, which Pulp counts the same.
pub async fn version_protection(
    c: &PulpClient,
    caps: &Capabilities,
    t: RepoType,
    version: &str,
) -> Result<(Vec<Publication>, Vec<(Distribution, &'static str)>)> {
    let q = [("repository", repo_of_version(version))];
    let mut pubs: Vec<Publication> = c.list_all(&c.api(t.publications()), &q, 100_000).await?;
    if t == RepoType::Deb && caps.has_endpoint(deb::VERBATIM_PUBLICATIONS) {
        pubs.extend(c.list_all::<Publication>(&c.api(deb::VERBATIM_PUBLICATIONS), &q, 100_000).await?);
    }
    let ds = distributions(c, t).await?;
    let by = protecting(version, &pubs, &ds).into_iter().map(|(d, why)| (d.clone(), why)).collect();
    Ok((pubs.into_iter().filter(|p| p.repository_version.as_deref() == Some(version)).collect(), by))
}

pub async fn find_by_name<T: serde::de::DeserializeOwned>(c: &PulpClient, collection: &str, name: &str) -> Result<Option<T>> {
    let p: Page<T> = c.list(collection, &[("name", name.into()), ("limit", "1".into())]).await?;
    Ok(p.results.into_iter().next())
}

/// File and Deb have only `mirror: bool`: any `mirror*` policy (the RPM values, from a mixed Content View) means mirror.
pub async fn sync(c: &PulpClient, t: RepoType, repo: &str, remote: Option<&str>, policy: &str) -> Result<Mutation> {
    sync_with(c, t, repo, remote, policy, json!({})).await
}

/// `sync` with more fields of the plugin's sync request in `body` (`optimize`, `skip_types`).
pub async fn sync_with(c: &PulpClient, t: RepoType, repo: &str, remote: Option<&str>, policy: &str, mut body: Value) -> Result<Mutation> {
    if let Some(r) = remote {
        body["remote"] = r.into();
    }
    match t {
        RepoType::Rpm => body["sync_policy"] = policy.into(),
        RepoType::File | RepoType::Deb => body["mirror"] = policy.starts_with("mirror").into(),
    }
    c.post(&format!("{repo}sync/"), &body).await
}

/// The publication fields that say how a publication of `t` publishes, not what: a rollback keeps them.
fn mode_fields(t: RepoType) -> &'static [&'static str] {
    match t {
        RepoType::Rpm => &["checksum_type", "compression_type", "layout", "repo_config"],
        RepoType::File => &["manifest"],
        RepoType::Deb => &[
            "simple",
            "structured",
            "layout",
            "signing_service",
            "publish_legacy_release_files",
            "publish_upstream_release_fields",
            "excluded_package_metadata_fields",
        ],
    }
}

/// The mode of publication `p` (a JSON object), for `ensure_publication`: `{"verbatim": true}` for a Deb verbatim
/// publication (`publications_for`), else its mode fields. A field that `p` lacks (an older server) is left out.
pub fn publication_mode(t: RepoType, p: &Value) -> Value {
    if deb::is_verbatim(p["pulp_href"].as_str().unwrap_or_default()) {
        return json!({ deb::VERBATIM: true });
    }
    mode_fields(t).iter().filter_map(|&k| p.get(k).map(|v| (k.to_string(), v.clone()))).collect()
}

/// The publications of `mode`: Deb verbatim ones for `{"verbatim": true}` (they have no options), else those of `t`.
pub fn publications_for(t: RepoType, mode: &Value) -> &'static str {
    if mode[deb::VERBATIM] == true { deb::VERBATIM_PUBLICATIONS } else { t.publications() }
}

/// Reuse a publication of the version that has `mode` (`reusable_publication`), else create one with it; with the
/// notes that say why a found one was not reused. `mode`: publication fields that must match (`null`: must be unset).
/// Only one with the publish settings of a new one is reused: after a change of the repository's settings, one made
/// before is not, and a new one has the new settings. The operator's Publish always uses `create_publication`.
pub async fn ensure_publication(c: &PulpClient, t: RepoType, version: &str, mode: &Value, on: OnTask<'_>) -> Result<(String, Vec<String>)> {
    let (found, notes) = reusable_publication(c, t, version, mode).await?;
    let p = match found {
        Some(p) => p,
        None => create_publication(c, t, version, mode, on).await?,
    };
    Ok((p, notes))
}

/// The publication that `ensure_publication` reuses, and why a found one is not: `own_publication`, where no store
/// records a publication of an operator's repository, so every one found must be as pulp-tui makes it. None when the
/// RPM repository signs its metadata: pulp_rpm stores no signing service in a publication, so one made before the
/// repository got its service (or with another key) cannot be told apart; Pulp signs a new one with the service of now.
pub async fn reusable_publication(c: &PulpClient, t: RepoType, version: &str, mode: &Value) -> Result<(Option<String>, Vec<String>)> {
    if t == RepoType::Rpm && rpm::signs_metadata(c, version).await? {
        return Ok((None, vec![]));
    }
    own_publication(c, t, version, mode, &[]).await
}

/// A publication of the version that has `mode` and, for File, the manifest name that a new one would get.
pub async fn find_publication(c: &PulpClient, t: RepoType, version: &str, mode: &Value) -> Result<Option<String>> {
    Ok(publication_candidates(c, t, version, mode).await?.first().map(|p| p["pulp_href"].as_str().unwrap_or_default().to_string()))
}

/// The publications of the version that have `mode` and, for File, the manifest name that a new one would get, in
/// Pulp's order (newest first).
async fn publication_candidates(c: &PulpClient, t: RepoType, version: &str, mode: &Value) -> Result<Vec<Value>> {
    let all: Vec<Value> = c.list_all(&c.api(publications_for(t, mode)), &[("repository_version", version.into())], 1_000).await?;
    let mut want = mode.as_object().cloned().unwrap_or_default();
    want.remove(deb::VERBATIM);
    if t == RepoType::File && !all.is_empty() && !want.contains_key("manifest") {
        want.insert("manifest".into(), publication_body(c, t, version, mode).await?["manifest"].clone());
    }
    Ok(all.into_iter().filter(|p| want.iter().all(|(k, v)| p[k] == *v)).collect())
}

/// The publication of `version` with `mode` that pulp-tui may reuse, and a note for each newer one that it does not:
/// the newest one that this database records (`recorded`), or that is as pulp-tui makes it (`foreign_reason` with
/// `new_publication`: no other role holder, the publish settings of a new one). Anyone who may view the repository and
/// has a publication creator role can publish its version with other settings; the caller then makes its own.
pub async fn own_publication(
    c: &PulpClient,
    t: RepoType,
    version: &str,
    mode: &Value,
    recorded: &[String],
) -> Result<(Option<String>, Vec<String>)> {
    let (candidates, mut notes) = (publication_candidates(c, t, version, mode).await?, vec![]);
    if candidates.is_empty() {
        return Ok((None, notes));
    }
    let new = new_publication(c, t, version, mode).await?;
    for p in &candidates {
        let href = p["pulp_href"].as_str().unwrap_or_default();
        match foreign_reason(c, p, &new, recorded.iter().any(|r| r == href)).await? {
            None => return Ok((Some(href.into()), notes)),
            Some((why, _)) => notes.push(format!("publication {href} is not reused: {why}")),
        }
    }
    Ok((None, notes))
}

/// The publish settings that a new publication of `version` made with `mode` gets: those of its body
/// (`publication_body`); the ones that the body leaves out and that Pulp takes from the repository
/// (`from_repository`) come from it, else from Pulp's defaults (`guarded`).
async fn new_publication(c: &PulpClient, t: RepoType, version: &str, mode: &Value) -> Result<Value> {
    let mut body = publication_body(c, t, version, mode).await?;
    // A Deb verbatim publication has no settings.
    if !from_repository(t).is_empty() && mode[deb::VERBATIM] != true {
        let repo: Value = c.get(&repo_of_version(version), &[]).await?;
        for &k in from_repository(t) {
            if body.get(k).is_none() && !repo[k].is_null() {
                body[k] = repo[k].clone();
            }
        }
    }
    Ok(body)
}

/// The publish settings that Pulp takes from the repository when a publish request leaves them out: pulp_rpm
/// `RpmPublicationViewSet.create` all of them; pulp_deb `publish` the excluded package fields (the field only exists in
/// newer pulp_deb). pulp_file's `manifest` is in `publication_body` already.
fn from_repository(t: RepoType) -> &'static [&'static str] {
    match t {
        RepoType::Rpm => mode_fields(t),
        RepoType::Deb => &["excluded_package_metadata_fields"],
        RepoType::File => &[],
    }
}

/// A new publication of `version`, made with `mode` and else the repository settings of now.
pub async fn create_publication(c: &PulpClient, t: RepoType, version: &str, mode: &Value, on: OnTask<'_>) -> Result<String> {
    let body = publication_body(c, t, version, mode).await?;
    create(c, &c.api(publications_for(t, mode)), &body, "/publications/", on).await
}

/// The request body of `create_publication`: the set fields of `mode` (Pulp refuses `null` for some).
pub async fn publication_body(c: &PulpClient, t: RepoType, version: &str, mode: &Value) -> Result<Value> {
    let mut body = json!({ "repository_version": version });
    for (k, v) in mode.as_object().into_iter().flatten().filter(|(k, v)| !v.is_null() && *k != deb::VERBATIM) {
        body[k] = v.clone();
    }
    match t {
        // pulp_file reads the repository `manifest` only for autopublish; a publish request defaults to PULP_MANIFEST.
        RepoType::File if body.get("manifest").is_none() => {
            let r: Value = c.get(&repo_of_version(version), &[("fields", "manifest".into())]).await?;
            if let Some(m) = r.get("manifest") {
                body["manifest"] = m.clone();
            }
        }
        _ => {}
    }
    Ok(body)
}

/// Create or re-point a distribution. Refuses to take over a base path owned by a
/// different distribution, or an existing distribution that lacks the given `labels`
/// (labels mark ownership; pass `{}` for no ownership check) or that pulp-tui cannot prove it made
/// (`refuse_foreign`). `db` = (label key, database id, aliases, the hrefs that the database records): a
/// distribution of another database is refused; one without the database label is adopted.
#[allow(clippy::too_many_arguments)]
pub async fn ensure_distribution(
    c: &PulpClient,
    t: RepoType,
    name: &str,
    base_path: &str,
    publication: Option<&str>,
    labels: &Value,
    db: Option<(&str, &str, &[String], &[String])>,
    on: OnTask<'_>,
) -> Result<String> {
    if let Some(d) = distribution_target(c, t, name, base_path, labels, db).await? {
        // Passed in `distribution_target`; this gives the label to adopt.
        let adopt = owner_check(&d, labels, db.map(|(key, id, aliases, _)| (key, id, aliases)))?;
        if let Some(body) = repoint_body(&d, publication, adopt) {
            let m = c.patch(&d.pulp_href, &body).await?;
            settle(c, m, on).await?;
        }
        return Ok(d.pulp_href);
    }
    let mut labels = labels.clone();
    if let Some((key, id, ..)) = db {
        labels[key] = id.into();
    }
    create(c, &c.api(t.distributions()), &distribution_body(name, base_path, publication, &labels), "/distributions/", on).await
}

/// The create body of a distribution in `ensure_distribution`; `distribution_target` compares an unrecorded one with it
/// (`refuse_foreign`).
fn distribution_body(name: &str, base_path: &str, publication: Option<&str>, labels: &Value) -> Value {
    json!({ "name": name, "base_path": base_path, "publication": publication, "pulp_labels": labels })
}

/// The PATCH of `ensure_distribution` for the existing distribution `d`: serve `publication` (only), and `adopt` (label
/// key, database id) into its labels; None when nothing changes.
fn repoint_body(d: &Distribution, publication: Option<&str>, adopt: Option<(String, String)>) -> Option<Value> {
    let repoint = d.publication.as_deref() != publication || d.repository.is_some() || d.repository_version.is_some();
    if !repoint && adopt.is_none() {
        return None;
    }
    let mut body = json!({});
    if repoint {
        body = json!({ "publication": publication, "repository": null });
        if d.repository_version.is_some() {
            body["repository_version"] = Value::Null;
        }
    }
    if let Some((key, id)) = adopt {
        // Pulp replaces the whole label map; the ownership labels are already present (`owner_check`).
        let mut all = d.pulp_labels.clone();
        all.insert(key, id);
        body["pulp_labels"] = json!(all);
    }
    Some(body)
}

/// What `ensure_distribution` does with distribution `name` at `base_path`, read from Pulp before any write: re-point
/// the one of that name (`Some`), or create one (`None`). `Err` (409) is its refusal: the one of that name lacks the
/// ownership `labels`, belongs to another database (`db`), serves another base path, is a checkpoint distribution or,
/// with `labels`, is not provably pulp-tui's (`refuse_foreign`); a new one overlaps the base path of another one
/// (`refuse_overlap`). A preview that calls it says what the run does.
pub async fn distribution_target(
    c: &PulpClient,
    t: RepoType,
    name: &str,
    base_path: &str,
    labels: &Value,
    db: Option<(&str, &str, &[String], &[String])>,
) -> Result<Option<Distribution>> {
    let Some(v) = find_by_name::<Value>(c, &c.api(t.distributions()), name).await? else {
        refuse_overlap(c, base_path).await?;
        return Ok(None);
    };
    let d: Distribution = serde_json::from_value(v.clone()).map_err(|e| PulpError::Decode(format!("distribution {name}: {e}")))?;
    // Ownership first: it says more than the path of a distribution that is not ours.
    owner_check(&d, labels, db.map(|(key, id, aliases, _)| (key, id, aliases)))?;
    if d.base_path != base_path {
        return Err(PulpError::Api { status: 409, message: format!("distribution {name} serves {} instead of {base_path}", d.base_path) });
    }
    refuse_checkpoint(name, d.checkpoint)?;
    if labels.as_object().is_some_and(|l| !l.is_empty()) {
        let recorded = db.is_some_and(|(.., hrefs)| hrefs.contains(&d.pulp_href));
        refuse_foreign(c, &format!("distribution {name}"), &v, &distribution_body(name, base_path, None, labels), recorded).await?;
    }
    Ok(Some(d))
}

/// The guarded fields of the object at `href`, each with the value that pulpcore 3.123.1 gives it when a create request
/// leaves it out (read back from new RPM, File and Deb objects). A field that an object lacks (another type, an older
/// server) is not compared. Secrets are not readable: `hidden_fields` says which are set.
///
/// A publication: its publish settings (`mode_fields` of every type), which decide what clients trust (`repo_config`:
/// `gpgcheck`; the Deb signing service) and how the metadata is made. No default (`None`): RPM `checksum_type`, which
/// pulp_rpm 3.27 takes from the upstream metadata when neither the request nor the repository sets it (not shown in
/// the API), and a mirror_complete sync publication has as `unknown`; it is compared only when the body or the
/// repository sets it (a publish request accepts only SHA-2, so nothing weaker hides there). Deb
/// `publish_upstream_release_fields` is write-only: never shown, never compared.
///
/// A repository, remote or distribution: the fields that decide where its content comes from, how it is trusted or
/// signed, who may download it, or which versions it keeps. pulp-tui's create bodies set none of them except a replica
/// repository's `remote`. Not the metadata and release signing services: a publish sets them on a snapshot repository
/// (`CvService::copy_settings`), and operators set them on a replica repository (USER_GUIDE "Replication").
fn guarded(href: &str) -> Vec<(&'static str, Option<Value>)> {
    let (null, empty) = (Some(Value::Null), Some(json!({})));
    if href.contains("/publications/") {
        return vec![
            ("checksum_type", None),
            ("compression_type", null.clone()),
            ("layout", Some("nested_alphabetically".into())),
            ("repo_config", empty),
            ("manifest", Some("PULP_MANIFEST".into())),
            ("simple", Some(false.into())),
            ("structured", Some(true.into())),
            ("signing_service", null.clone()),
            ("publish_legacy_release_files", Some(false.into())),
            ("publish_upstream_release_fields", None),
            ("excluded_package_metadata_fields", Some(json!([]))),
        ];
    }
    vec![
        ("content_guard", null.clone()),
        ("remote", null.clone()),
        ("retain_repo_versions", null.clone()),
        ("autopublish", Some(false.into())),
        ("retain_package_versions", Some(0.into())),
        ("package_signing_service", null.clone()),
        ("package_signing_fingerprint", null.clone()),
        ("package_signing_fingerprint_release_overrides", empty.clone()),
        ("repo_config", empty),
        ("tls_validation", Some(true.into())),
        ("ca_cert", null.clone()),
        ("client_cert", null.clone()),
        ("proxy_url", null.clone()),
        ("headers", null.clone()),
        ("sles_auth_token", null.clone()),
        ("gpgkey", null),
    ]
}

/// The guarded fields (`guarded`) of `obj`, as Pulp shows it, that differ from a new one made with the create `body`
/// (a field in `body`, else Pulp's default; neither: not compared): `retain_repo_versions is 1, not null`. Null, `""`, `[]` and `{}` count as
/// the same (unset). A set secret counts too (`password is set`): pulp-tui sets none. Pulp's default is fine also where
/// `body` sets the field, except on a publication: there it adds no trust (a replica repository whose remote was
/// deleted has none), but a publication with the default `repo_config` drops the repository's `gpgcheck`.
fn planted(obj: &Value, body: &Value) -> Vec<String> {
    let href = obj["pulp_href"].as_str().unwrap_or_default();
    let lenient = !href.contains("/publications/");
    let mut out: Vec<String> = guarded(href)
        .into_iter()
        .filter_map(|(k, default)| {
            let (have, want) = (obj.get(k)?, body.get(k).or(default.as_ref())?);
            let fine = default.as_ref().is_some_and(|d| lenient && same(have, d));
            (!same(have, want) && !fine).then(|| format!("{k} is {have}, not {want}"))
        })
        .collect();
    let secrets = obj["hidden_fields"].as_array().into_iter().flatten().filter(|h| h["is_set"] == true);
    out.extend(secrets.filter_map(|h| h["name"].as_str()).filter(|n| body.get(n).is_none()).map(|n| format!("{n} is set")));
    out
}

/// Whether two values of a field are the same (`planted`): equal, or both unset (null, `""`, `[]` or `{}`).
fn same(a: &Value, b: &Value) -> bool {
    let unset =
        |v: &Value| v.is_null() || v == "" || v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(|o| o.is_empty());
    a == b || (unset(a) && unset(b))
}

/// Refuses (409) to take over `what` (`distribution d`), the object `obj` that pulp-tui found by its name (as Pulp
/// shows it), unless this database records it (`recorded`), or it is as pulp-tui makes it with the create `body`: no
/// one but the current Pulp user holds an object role on it (`{href}list_roles/`; none at all is fine), and no guarded
/// field differs from a new one (`planted`). Labels do not prove that pulp-tui made it: any user who may create the
/// object may set them, and Pulp gives that user the owner role. Roles do not prove it either: that user may hand the
/// owner role to this user and drop its own. A group role, or roles that this user may not read, are refused too. An
/// object that pulp-tui made before a crash passes.
pub async fn refuse_foreign(c: &PulpClient, what: &str, obj: &Value, body: &Value, recorded: bool) -> Result<()> {
    let Some((why, fix)) = foreign_reason(c, obj, body, recorded).await? else { return Ok(()) };
    let message = format!("{what} exists, but this database does not record it and {why}: delete it, or {fix}, then try again");
    Err(PulpError::Api { status: 409, message })
}

/// The decision of `refuse_foreign` and `own_publication`: why `obj` is not provably pulp-tui's, and what to do;
/// `None` when this database records it or it is as pulp-tui makes it with `body`.
async fn foreign_reason(c: &PulpClient, obj: &Value, body: &Value, recorded: bool) -> Result<Option<(String, &'static str)>> {
    if recorded {
        return Ok(None);
    }
    Ok(match role_refusal(c, obj["pulp_href"].as_str().unwrap_or_default()).await? {
        None => field_refusal(obj, body),
        roles => roles,
    })
}

/// Why the object roles of the object at `href` do not show that pulp-tui made it (`refuse_foreign`), and what to do: a
/// role of another principal (`foreign_roles`), or roles that this user may not read. The filesystem export asks only
/// this: it writes the operator's own publication as it is.
pub async fn role_refusal(c: &PulpClient, href: &str) -> Result<Option<(String, &'static str)>> {
    let roles: Value = match c.get(&format!("{href}list_roles/"), &[]).await {
        Ok(v) => v,
        Err(e) if matches!(e.status(), Some(403 | 404)) => {
            return Ok(Some((format!("its roles cannot be read ({e})"), "let this Pulp user read its roles")));
        }
        Err(e) => return Err(e),
    };
    // pulpcore 3.63 has no `login/`; without permission to read users, the Basic-auth user is the one Pulp accepted.
    let me = super::caps::current_user(c).await?.map(|u| u.username).or_else(|| c.username().map(String::from));
    let held = foreign_roles(&roles, me.as_deref());
    Ok((!held.is_empty())
        .then(|| (format!("{} on it", held.join(", ")), if held.len() == 1 { "remove that role" } else { "remove those roles" })))
}

/// Why the guarded fields of `obj` do not show that pulp-tui made it with `body` (`planted`), and what to do.
fn field_refusal(obj: &Value, body: &Value) -> Option<(String, &'static str)> {
    match planted(obj, body).as_slice() {
        [] => None,
        [one] => Some((format!("its field differs from a new one ({one})"), "set it back")),
        all => Some((format!("its fields differ from a new one ({})", all.join("; ")), "set them back")),
    }
}

/// The object roles in a `list_roles/` answer that a principal other than user `me` holds: `user eve has role
/// rpm.rpmdistribution_owner`. Every group counts: pulp-tui cannot tell whether `me` is its only member.
fn foreign_roles(roles: &Value, me: Option<&str>) -> Vec<String> {
    let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
    let mut out = vec![];
    for r in roles["roles"].as_array().into_iter().flatten() {
        let users = names(&r["users"]).into_iter().filter(|u| Some(u.as_str()) != me).map(|u| format!("user {u}"));
        let groups = names(&r["groups"]).into_iter().map(|g| format!("group {g}"));
        out.extend(users.chain(groups).map(|p| format!("{p} has role {}", r["role"].as_str().unwrap_or_default())));
    }
    out
}

/// Refuse a new distribution at `base_path` that another distribution has, contains or is inside of
/// (`overlapping_distribution`), before the POST.
async fn refuse_overlap(c: &PulpClient, base_path: &str) -> Result<()> {
    let Some(o) = overlapping_distribution(c, base_path).await? else { return Ok(()) };
    let message = if o.base_path == base_path {
        format!("base path {base_path} is used by distribution {}", o.name)
    } else {
        format!("base path {base_path} overlaps base path {} of distribution {}", o.base_path, o.name)
    };
    Err(PulpError::Api { status: 409, message })
}

/// A distribution (any type) whose base path overlaps `base_path`: the same path, a path above it or a path below it.
/// Pulp refuses a new distribution there (HTTP 400 "Overlaps with an existing distribution.", COMPATIBILITY.md). The
/// filters `base_path__in` and `base_path__contains` exist in every supported pulpcore.
pub async fn overlapping_distribution(c: &PulpClient, base_path: &str) -> Result<Option<Distribution>> {
    let coll = c.api("distributions/");
    let parts: Vec<&str> = base_path.split('/').collect();
    // shortcut: `__in` splits at commas, so only Pulp (400) refuses a path above with a comma (a replicated path).
    let at_or_above = (1..=parts.len()).map(|n| parts[..n].join("/")).collect::<Vec<_>>().join(",");
    let found: Page<Distribution> = c.list(&coll, &[("base_path__in", at_or_above), ("limit", "1".into())]).await?;
    if let Some(d) = found.results.into_iter().next() {
        return Ok(Some(d));
    }
    let below = format!("{base_path}/");
    let found: Vec<Distribution> = c.list_all(&coll, &[("base_path__contains", below.clone())], 100_000).await?;
    Ok(found.into_iter().find(|d| d.base_path.starts_with(&below)))
}

/// Whether the user of `c` is a Pulp administrator (superuser), whose reads Pulp does not scope. Only an administrator
/// may list `access_policies/` (pulpcore's default policy, "principal": "admin", in 3.63 to 3.123). pulpcore scopes the
/// reads of other users by view permission, so for them a 404 can also mean "no permission". Any HTTP refusal: not one.
pub async fn sees_everything(c: &PulpClient) -> Result<bool> {
    match c.get::<Value>(&c.api("access_policies/"), &[("limit", "1".into())]).await {
        Ok(_) => Ok(true),
        Err(e) if e.status().is_some() => Ok(false),
        Err(e) => Err(e),
    }
}

/// Pulp refuses a publication or version binding on a checkpoint distribution (HTTP 400, "The 'checkpoint'
/// attribute may only be used with the 'repository' attribute"): refuse it before any write, and say what to do.
pub fn refuse_checkpoint(name: &str, checkpoint: bool) -> Result<()> {
    if !checkpoint {
        return Ok(());
    }
    let message = format!(
        "distribution {name} is a checkpoint distribution and Pulp refuses to pin it; edit the distribution, clear Checkpoint, then pin it"
    );
    Err(PulpError::Api { status: 409, message })
}

/// Ownership of an existing distribution: it must carry `labels` and must not belong to another
/// database (`db` as in `ensure_distribution`). Returns the database-id label to adopt, if any.
fn owner_check(d: &Distribution, labels: &Value, db: Option<(&str, &str, &[String])>) -> Result<Option<(String, String)>> {
    let name = &d.name;
    let owned = labels.as_object().into_iter().flatten().all(|(k, v)| d.pulp_labels.get(k).map(String::as_str) == v.as_str());
    if !owned {
        let message = format!(
            "distribution {name} exists but lacks ownership labels {labels}: restore them or delete the distribution, then try again"
        );
        return Err(PulpError::Api { status: 409, message });
    }
    let Some((key, id, aliases)) = db else { return Ok(None) };
    let adopt = label_owner(&d.pulp_labels, key, id, aliases).map_err(|o| PulpError::Api {
        status: 409,
        message: format!(
            "distribution {name} is owned by another pulp-tui database ({o}): use that database, or delete the distribution, then try again"
        ),
    })?;
    Ok(adopt.then(|| (key.to_string(), id.to_string())))
}

/// Move a distribution at `href` to `base_path` in place, after the checks of `owner_check`, and
/// wait for the task. `Ok(false)`: it already serves at `base_path` and needs no adoption (nothing sent).
pub async fn move_distribution(
    c: &PulpClient,
    href: &str,
    base_path: &str,
    labels: &Value,
    db: Option<(&str, &str, &[String])>,
    on: OnTask<'_>,
) -> Result<bool> {
    let d: Distribution = c.get(href, &[]).await?;
    let adopt = owner_check(&d, labels, db)?;
    if d.base_path == base_path && adopt.is_none() {
        return Ok(false);
    }
    let mut body = json!({ "base_path": base_path });
    if let Some((key, id)) = adopt {
        // Pulp replaces the whole label map; `labels` are already present (checked above).
        let mut all = d.pulp_labels.clone();
        all.insert(key, id);
        body["pulp_labels"] = json!(all);
    }
    let m = c.patch(href, &body).await?;
    settle(c, m, on).await?;
    Ok(true)
}

/// Who owns an object by its database-id label: `Ok(false)` this database, `Ok(true)` nobody
/// yet or an alias of this database (set the label), `Err(id)` another database.
pub fn label_owner(labels: &BTreeMap<String, String>, key: &str, id: &str, aliases: &[String]) -> std::result::Result<bool, String> {
    match labels.get(key) {
        Some(v) if v == id => Ok(false),
        Some(v) if !aliases.contains(v) => Err(v.clone()),
        _ => Ok(true),
    }
}

/// Large pages: with offset paging, 127,000 units took about 4 minutes at 500 per page.
pub const CONTENT_PAGE: &str = "5000";

/// Hrefs of all content units (any type) of a version. The generic endpoint returns no
/// type field; callers classify by href path (`/content/rpm/packages/`, ...).
pub async fn content_in(c: &PulpClient, version: &str) -> Result<Vec<String>> {
    let q = [("repository_version", version.to_string()), ("fields", "pulp_href".into()), ("limit", CONTENT_PAGE.into())];
    let v: Vec<Value> = c.list_all(&c.api("content/"), &q, 2_000_000).await?;
    Ok(v.into_iter().filter_map(|x| x["pulp_href"].as_str().map(str::to_string)).collect())
}

/// A new version of `repo` without `units` (any content type).
pub async fn remove_content(c: &PulpClient, repo: &str, units: Vec<String>) -> Result<Mutation> {
    c.post(&format!("{repo}modify/"), &json!({ "remove_content_units": units })).await
}

/// A new version of `repo` with `units` added (any content type), exactly those: no related units.
pub async fn add_content(c: &PulpClient, repo: &str, units: Vec<String>) -> Result<Mutation> {
    c.post(&format!("{repo}modify/"), &json!({ "add_content_units": units })).await
}

/// Set label `key` of the content unit `href` to `value`, or unset it (`None`); Pulp answers at once, no task.
pub async fn set_label(c: &PulpClient, href: &str, key: &str, value: Option<&str>) -> Result<Mutation> {
    match value {
        Some(v) => c.post(&format!("{href}set_label/"), &json!({ "key": key, "value": v })).await,
        None => c.post(&format!("{href}unset_label/"), &json!({ "key": key })).await,
    }
}

/// A new latest version of `repo` with the content of its older `version`. Pulp makes no version when
/// the latest one already has that content.
pub async fn restore_version(c: &PulpClient, repo: &str, version: &str) -> Result<Mutation> {
    c.post(&format!("{repo}modify/"), &json!({ "base_version": version })).await
}

/// Check the files of the content of `version` and download missing ones (with `verify_checksums`, also
/// corrupt ones) again from a remote. pulpcore 3.123 repairs the whole domain when the version has no content.
pub async fn repair_version(c: &PulpClient, version: &str, verify_checksums: bool) -> Result<Mutation> {
    c.post(&format!("{version}repair/"), &json!({ "verify_checksums": verify_checksums })).await
}

pub const RECLAIM_SPACE: &str = "repositories/reclaim_space/";

/// Delete the stored files of the content that only `repo` has and that a remote can give again; the content
/// stays (on demand). The versions in `keep` keep their files.
pub async fn reclaim_space(c: &PulpClient, repo: &str, keep: &[String]) -> Result<Mutation> {
    let mut body = json!({ "repo_hrefs": [repo] });
    if !keep.is_empty() {
        body["repo_versions_keeplist"] = keep.into();
    }
    c.post(&c.api(RECLAIM_SPACE), &body).await
}

/// Units of a version that `sharing_repositories` reads (one page), and hrefs in one `__in` query (URL length).
const SHARE_SAMPLE: usize = 200;
const HREFS_PER_QUERY: usize = 40;

/// The other repositories that have some units of a repository version.
pub struct Sharing {
    /// Their names, sorted.
    pub names: Vec<String>,
    /// Units read (at most `SHARE_SAMPLE`).
    pub read: usize,
    /// Units in the version.
    pub total: u64,
}

/// The repositories other than `repo` that have some of the first `SHARE_SAMPLE` units of its `version`
/// (`repository_versions/?content__in=`: the versions with any of them, in pulpcore 3.63 to 3.123).
/// shortcut: a repository that has only units after the sample is not named; read every unit if operators need it.
pub async fn sharing_repositories(c: &PulpClient, repo: &str, version: &str) -> Result<Sharing> {
    let q = [("repository_version", version.to_string()), ("fields", "pulp_href".into()), ("limit", SHARE_SAMPLE.to_string())];
    let page = c.list::<Value>(&c.api("content/"), &q).await?;
    let units: Vec<&str> = page.results.iter().filter_map(|u| u["pulp_href"].as_str()).collect();
    let mut others = BTreeSet::new();
    for chunk in units.chunks(HREFS_PER_QUERY) {
        let q = [("content__in", chunk.join(",")), ("fields", "repository".into())];
        for v in c.list_all::<Value>(&c.api("repository_versions/"), &q, 100_000).await? {
            others.extend(v["repository"].as_str().filter(|r| *r != repo).map(String::from));
        }
    }
    let others: Vec<String> = others.into_iter().collect();
    let mut names = vec![];
    for chunk in others.chunks(HREFS_PER_QUERY) {
        let q = [("pulp_href__in", chunk.join(",")), ("fields", "name".into())];
        let found = c.list_all::<Value>(&c.api("repositories/"), &q, 100_000).await?;
        names.extend(found.iter().filter_map(|r| r["name"].as_str().map(String::from)));
    }
    names.sort();
    Ok(Sharing { names, read: units.len(), total: page.count })
}

/// Bytes of hrefs in one copy or modify body. Pulp refuses a body above Django's
/// `DATA_UPLOAD_MAX_MEMORY_SIZE` (default 2,621,440) with HTTP 400; this leaves room for the rest.
const BATCH_BYTES: usize = 2_000_000;

/// `hrefs` in batches that each fit in one request body, sized by the longest href (with its JSON
/// quotes and comma). An empty list is one empty batch: it still makes the request (an empty version).
pub fn batches(hrefs: &[String]) -> Vec<&[String]> {
    let longest = hrefs.iter().map(|h| h.len() + 3).max().unwrap_or(1);
    let mut out: Vec<_> = hrefs.chunks((BATCH_BYTES / longest).max(1)).collect();
    if out.is_empty() {
        out.push(hrefs);
    }
    out
}

/// Human-readable identity of each package or file in a version (NEVRA or path+digest) for diffs.
/// Same keys as a Content View selection, which compares against them; `all_content_keys` has every type.
pub async fn content_keys(c: &PulpClient, t: RepoType, version: Option<&str>) -> Result<BTreeSet<String>> {
    let Some(v) = version else { return Ok(BTreeSet::new()) };
    Ok(match t {
        RepoType::Rpm => rpm::packages_in(c, v).await?.iter().map(Package::nevra).collect(),
        RepoType::File => file::files_in(c, v).await?.iter().map(file::key).collect(),
        RepoType::Deb => deb::packages_in(c, v).await?.iter().map(DebPackage::key).collect(),
    })
}

/// Keys of every unit of a version, of each content type of `t`, prefixed with the type
/// (`advisory FIXTURE-2026:0001`): for the Versions compare. Fetches only the fields of the keys.
/// A type that the server has no endpoint for is left out (`not_compared` names it).
pub async fn all_content_keys(c: &PulpClient, caps: &Capabilities, t: RepoType, version: &str) -> Result<BTreeSet<String>> {
    content_keys_except(c, caps, t, version, &[]).await
}

/// `all_content_keys` without the content types at the API paths `skip`.
pub async fn content_keys_except(
    c: &PulpClient,
    caps: &Capabilities,
    t: RepoType,
    version: &str,
    skip: &[&str],
) -> Result<BTreeSet<String>> {
    Ok(content_units_except(c, caps, t.content_types(), version, skip).await?.into_keys().collect())
}

/// `content_keys_except`, each key with the `pulp_href` of its unit (`diff_units`).
pub async fn content_units_except(
    c: &PulpClient,
    caps: &Capabilities,
    types: &[ContentType],
    version: &str,
    skip: &[&str],
) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for ct in types.iter().filter(|ct| !skip.contains(&ct.path) && caps.has_endpoint(ct.path)) {
        let fields = if ct.fields.contains("pulp_href") { ct.fields.to_string() } else { format!("pulp_href,{}", ct.fields) };
        let q = [("repository_version", version.to_string()), ("fields", fields), ("limit", CONTENT_PAGE.into())];
        let units: Vec<Value> = c.list_all(&c.api(ct.path), &q, 2_000_000).await?;
        out.extend(units.iter().map(|u| ((ct.key)(u), u["pulp_href"].as_str().unwrap_or_default().to_string())));
    }
    Ok(out)
}

/// The line that names the content types of `types` that the server has no endpoint for, if any.
pub fn not_compared(caps: &Capabilities, types: &[ContentType]) -> Option<String> {
    let absent: Vec<&str> = types.iter().filter(|ct| !caps.has_endpoint(ct.path)).map(|ct| ct.label).collect();
    (!absent.is_empty()).then(|| format!("not compared (not on this server): {}", absent.join(", ")))
}

/// The publication a distribution (JSON) serves, picked as pulpcore picks it: its own; else the newest
/// one of its repository version; else the newest one of the newest published version of its repository.
/// pulpcore picks among all publication types, so Deb verbatim publications count too. A checkpoint distribution
/// serves the newest checkpoint publication of its repository (by creation), at `served_url` only.
pub async fn served_publication(c: &PulpClient, caps: &Capabilities, t: RepoType, d: &Value) -> Result<Option<Value>> {
    if let Some(p) = d["publication"].as_str() {
        return Ok(Some(c.get(p, &[]).await?));
    }
    let q = match (d["repository_version"].as_str(), d["repository"].as_str()) {
        (Some(v), _) => ("repository_version", v),
        (None, Some(r)) => ("repository", r),
        (None, None) => return Ok(None),
    };
    let pubs = publications_where(c, caps, t, q).await?;
    if d["checkpoint"] == true {
        return Ok(pubs.iter().filter(|p| p["checkpoint"] == true).max_by_key(|p| p["pulp_created"].as_str()).cloned());
    }
    Ok(newest(pubs.iter()).cloned())
}

/// The URL where a distribution at `base` serves publication `p`: `base`, or for a checkpoint distribution
/// `<base>/<timestamp>/` (pulpcore `CHECKPOINT_TS_FORMAT` `%Y%m%dT%H%M%SZ` of `pulp_created`); its bare base path
/// only lists the timestamps.
/// shortcut: reads the UTC time off the API string (`Z`, pulpcore TIME_ZONE = "UTC"); parse the offset if a server sets another zone.
pub fn served_url(base: &str, checkpoint: bool, p: &Value) -> String {
    if !checkpoint {
        return base.into();
    }
    let ts: String = p["pulp_created"].as_str().unwrap_or_default().chars().take(19).filter(|c| !matches!(c, '-' | ':')).collect();
    format!("{}/{ts}Z/", base.trim_end_matches('/'))
}

/// The publications of `t` that match one filter (`repository` or `repository_version`), Deb verbatim ones included.
pub async fn publications_where(c: &PulpClient, caps: &Capabilities, t: RepoType, (k, v): (&str, &str)) -> Result<Vec<Value>> {
    let q = [(k, v.to_string())];
    let mut pubs: Vec<Value> = c.list_all(&c.api(t.publications()), &q, 100_000).await?;
    if t == RepoType::Deb && caps.has_endpoint(deb::VERBATIM_PUBLICATIONS) {
        pubs.extend(c.list_all::<Value>(&c.api(deb::VERBATIM_PUBLICATIONS), &q, 100_000).await?);
    }
    Ok(pubs)
}

/// pulpcore's pick: the publication of the highest repository version, then the newest one.
pub fn newest<'a>(pubs: impl Iterator<Item = &'a Value>) -> Option<&'a Value> {
    pubs.max_by_key(|p| (version_number(p["repository_version"].as_str().unwrap_or_default()), p["pulp_created"].as_str()))
}

/// What `d` serves after publication `href` is deleted, when it serves `href` now: `Some(None)` nothing,
/// `Some(Some(p))` publication `p`. `None`: `d` does not serve `href`. `pubs`: the publications of the
/// repository of `href`. Pulp unbinds a pinned distribution (`on_delete=SET_NULL`); a repository or
/// version binding moves to the next newest publication. A checkpoint distribution serves a checkpoint
/// `href` at its own timestamp (`served_url`), which then serves the newest checkpoint publication created before it.
pub fn served_after_delete<'a>(d: &Distribution, href: &str, pubs: &'a [Value]) -> Option<Option<&'a Value>> {
    if let Some(p) = &d.publication {
        return (p == href).then_some(None);
    }
    let deleted = pubs.iter().find(|p| p["pulp_href"] == href)?;
    let repo = repo_of_version(deleted["repository_version"].as_str()?);
    if d.checkpoint {
        if d.repository.as_deref() != Some(repo.as_str()) || deleted["checkpoint"] != true {
            return None;
        }
        let before = |p: &&Value| p["checkpoint"] == true && p["pulp_created"].as_str() < deleted["pulp_created"].as_str();
        return Some(pubs.iter().filter(before).max_by_key(|p| p["pulp_created"].as_str()));
    }
    let candidates: Vec<&Value> = match (&d.repository_version, &d.repository) {
        (Some(v), _) => pubs.iter().filter(|p| p["repository_version"] == v.as_str()).collect(),
        (None, Some(r)) if *r == repo => pubs.iter().collect(),
        _ => return None,
    };
    (newest(candidates.iter().copied())?["pulp_href"] == href).then(|| newest(candidates.into_iter().filter(|p| p["pulp_href"] != href)))
}

/// Fetch what a distribution actually serves and compare it with a repository version:
/// File manifests must list exactly the version's files; RPM and Deb metadata must be served and
/// the smallest package must be downloadable with the expected digest. `publication` is the served
/// one: its RPM `layout`, File `manifest` and Deb `simple`/`structured` say where the content is.
pub async fn verify_served(c: &PulpClient, t: RepoType, base_url: &str, version: &str, publication: &Value) -> Result<String> {
    let base = if base_url.ends_with('/') { base_url.to_string() } else { format!("{base_url}/") };
    match t {
        RepoType::Rpm => rpm::verify(c, &base, version, publication["layout"].as_str().unwrap_or_default()).await,
        RepoType::File => file::verify(c, &base, version, publication["manifest"].as_str()).await,
        RepoType::Deb => deb::verify(c, &base, version, publication).await,
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Keys in both with another unit: content in Pulp never changes, so another unit is other content.
    pub changed: Vec<String>,
}

pub fn diff(old: &BTreeSet<String>, new: &BTreeSet<String>) -> Diff {
    Diff { added: new.difference(old).cloned().collect(), removed: old.difference(new).cloned().collect(), changed: vec![] }
}

/// `diff` of two `content_units_except` maps, with the keys whose unit href differs as `changed`.
pub fn diff_units(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Diff {
    let keys = |m: &BTreeMap<String, String>| m.keys().cloned().collect();
    let changed = new.iter().filter(|(k, h)| old.get(*k).is_some_and(|o| o != *h)).map(|(k, _)| k.clone()).collect();
    Diff { changed, ..diff(&keys(old), &keys(new)) }
}

impl Diff {
    pub fn lines(&self, old: &str, new: &str) -> Vec<String> {
        let mut head = format!("{old} -> {new}: +{} added, -{} removed", self.added.len(), self.removed.len());
        if !self.changed.is_empty() {
            head += &format!(", ~{} changed", self.changed.len());
        }
        let mut out = vec![head, String::new()];
        out.extend(self.added.iter().map(|k| format!("+ {k}")));
        out.extend(self.removed.iter().map(|k| format!("- {k}")));
        out.extend(self.changed.iter().map(|k| format!("~ {k}")));
        out
    }
}

/// Deletes an unfinished chunked upload when its future is dropped (the job was aborted with Esc).
/// Disarmed once the upload is committed: then a Pulp task uses it and must not lose it.
struct DeleteOnDrop(Option<(PulpClient, String)>);

impl Drop for DeleteOnDrop {
    fn drop(&mut self) {
        // shortcut: a quit stops the runtime before this delete runs; Pulp keeps that upload until its own cleanup.
        if let (Some((c, href)), Ok(rt)) = (self.0.take(), tokio::runtime::Handle::try_current()) {
            rt.spawn(async move {
                let _ = c.delete(&href).await;
            });
        }
    }
}

#[derive(Debug, Clone)]
pub struct UploadResult {
    pub content_href: String,
    pub sha256: String,
    pub task: Option<Task>,
}

/// A file of `size` bytes goes through the chunked upload API (`uploads/`).
pub fn chunked(c: &PulpClient, size: u64) -> bool {
    size as usize > c.upload_chunk()
}

/// Upload a local file as RPM package, File content or Deb package, optionally adding it to a repository
/// (`relative_path`: File only; Deb sets the pool path itself, see `deb::upload` for its release).
/// `overwrite` false: the task fails when the repository has other content with the same key (Pulp's default replaces it).
#[allow(clippy::too_many_arguments)]
pub async fn upload(
    c: &PulpClient,
    t: RepoType,
    path: &Path,
    relative_path: Option<&str>,
    repository: Option<&str>,
    overwrite: bool,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
    on: OnTask<'_>,
) -> Result<UploadResult> {
    let mut fields: Vec<(&str, String)> = vec![];
    if let Some(r) = repository {
        fields.push(("repository", r.into()));
    }
    if !overwrite {
        fields.push(("overwrite", "false".into()));
    }
    match t {
        RepoType::Rpm | RepoType::Deb => {}
        RepoType::File => {
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("upload");
            fields.push(("relative_path", relative_path.unwrap_or(file_name).into()));
        }
    }
    upload_fields(c, t.content(), path, fields, progress, on).await
}

/// The artifacts collection: `upload_fields` to it makes an artifact (a large file: `commit/` of the upload).
pub const ARTIFACTS: &str = "artifacts/";

/// Upload a local file with the form `fields` (`repository`, ...) to the content endpoint `content`.
/// Small files go in one request; large ones use the chunked upload API. The server's
/// digest is compared with the local one, and an unfinished chunked upload is deleted on failure.
pub async fn upload_fields(
    c: &PulpClient,
    content: &str,
    path: &Path,
    mut fields: Vec<(&str, String)>,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
    on: OnTask<'_>,
) -> Result<UploadResult> {
    let io = |e: std::io::Error| PulpError::Config(format!("{}: {e}", path.display()));
    let size = tokio::fs::metadata(path).await.map_err(io)?.len();
    let mut f = tokio::fs::File::open(path).await.map_err(io)?;
    let mut hasher = Sha256::new();
    let (m, upload_href) = if !chunked(c, size) {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf).await.map_err(io)?;
        hasher.update(&buf);
        progress(size, size);
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("upload").to_string();
        (c.post_form(&c.api(content), &fields, Some((file_name, buf))).await?, None)
    } else {
        let (m, href) = post_chunked(c, content, &mut fields, (&mut f, size, path), &mut hasher, progress).await?;
        (m, Some(href))
    };
    uploaded(c, m, upload_href, (content, hex::encode(hasher.finalize())), on).await
}

/// Send file `f` (`size` bytes, read from `path`) through the chunked upload API, then the POST that consumes the
/// upload: the content form `fields` with `upload`, or for `ARTIFACTS` its `commit/`. A failed upload is deleted.
async fn post_chunked(
    c: &PulpClient,
    content: &str,
    fields: &mut Vec<(&str, String)>,
    file: (&mut tokio::fs::File, u64, &Path),
    hasher: &mut Sha256,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<(Mutation, String)> {
    let Mutation::Object(o) = c.post(&c.api("uploads/"), &json!({ "size": file.1 })).await? else {
        return Err(PulpError::Decode("upload create returned no object".into()));
    };
    let href = o["pulp_href"].as_str().ok_or_else(|| PulpError::Decode("upload without href".into()))?.to_string();
    let mut guard = DeleteOnDrop(Some((c.clone(), href.clone())));
    let res = async {
        put_chunks(c, &href, file, hasher, progress).await?;
        if content == ARTIFACTS {
            return c.post(&format!("{href}commit/"), &json!({ "sha256": hex::encode(hasher.clone().finalize()) })).await;
        }
        fields.push(("upload", href.clone()));
        c.post_form(&c.api(content), fields, None).await
    }
    .await;
    guard.0 = None;
    match res {
        Ok(m) => Ok((m, href)),
        Err(e) => {
            let _ = c.delete(&href).await;
            Err(e)
        }
    }
}

/// PUT the `size` bytes of file `f` (read from `path`) to upload `href` in chunks, and add them to `hasher`.
async fn put_chunks(
    c: &PulpClient,
    href: &str,
    (f, size, path): (&mut tokio::fs::File, u64, &Path),
    hasher: &mut Sha256,
    progress: &(dyn Fn(u64, u64) + Send + Sync),
) -> Result<()> {
    let chunk = c.upload_chunk();
    for offset in (0..size).step_by(chunk) {
        let mut buf = Vec::with_capacity(chunk);
        let read = (&mut *f).take(chunk as u64).read_to_end(&mut buf).await;
        let n = read.map_err(|e| PulpError::Config(format!("{}: {e}", path.display())))? as u64;
        hasher.update(&buf);
        // A file that shrank after its size was read sends a bad range here, and Pulp refuses the upload.
        c.put_chunk(href, (offset, (offset + n).saturating_sub(1), size), buf).await?;
        progress(offset + n, size);
    }
    Ok(())
}

/// Wait for the upload mutation `m`; the unit it made under `content` must have the local digest `sha256`. When the
/// task fails, a leftover chunked upload (`upload_href`) is deleted.
async fn uploaded(
    c: &PulpClient,
    m: Mutation,
    upload_href: Option<String>,
    (content, sha256): (&str, String),
    on: OnTask<'_>,
) -> Result<UploadResult> {
    let obj = if let Mutation::Object(o) = &m { Some(o.clone()) } else { None };
    let task = match settle(c, m, on).await {
        Ok(t) => t,
        Err(e) => {
            if let Some(h) = upload_href {
                // Pulp deletes the upload when it consumes it; this only removes leftovers.
                let _ = c.delete(&h).await;
            }
            return Err(e);
        }
    };
    // A Deb upload task also names the release records it made.
    let content_href = created_href(obj.as_ref(), task.as_ref(), &format!("/{content}"))?;
    check_digest(c, &content_href, &sha256).await?;
    Ok(UploadResult { content_href, sha256, task })
}

/// The uploaded unit `content_href` must have the local digest `sha256`: Pulp can return an existing unit instead.
pub async fn check_digest(c: &PulpClient, content_href: &str, sha256: &str) -> Result<()> {
    // pulp_deb 3.11 answers HTTP 500 to a source package read without `artifacts`; other types ignore the name.
    let content: Value = c.get(content_href, &[("fields", "sha256,artifacts".into())]).await?;
    if content["sha256"].as_str() != Some(sha256) {
        return Err(PulpError::Decode(format!("digest mismatch for {content_href}: local {sha256}, server {}", content["sha256"])));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_owner_rules() {
        let l = |v: Option<&str>| v.map(|x| BTreeMap::from([("pulp_tui_db".to_string(), x.to_string())])).unwrap_or_default();
        let aliases = vec!["old".to_string()];
        assert_eq!(label_owner(&l(Some("me")), "pulp_tui_db", "me", &aliases), Ok(false));
        assert_eq!(label_owner(&l(None), "pulp_tui_db", "me", &aliases), Ok(true));
        assert_eq!(label_owner(&l(Some("old")), "pulp_tui_db", "me", &aliases), Ok(true));
        assert_eq!(label_owner(&l(Some("other")), "pulp_tui_db", "me", &aliases), Err("other".into()));
    }

    #[test]
    fn only_roles_of_other_principals_are_foreign() {
        let roles = |r: Value| json!({ "roles": r });
        let owner = |users: Value, groups: Value| json!({ "role": "x.owner", "users": users, "groups": groups });
        assert!(foreign_roles(&roles(json!([owner(json!(["me"]), json!([]))])), Some("me")).is_empty(), "made by me");
        assert!(foreign_roles(&roles(json!([])), Some("me")).is_empty(), "no role at all");
        assert!(foreign_roles(&json!({}), None).is_empty());
        let two = roles(json!([owner(json!(["me", "eve"]), json!([])), { "role": "x.viewer", "users": [], "groups": ["devs"] }]));
        assert_eq!(foreign_roles(&two, Some("me")), ["user eve has role x.owner", "group devs has role x.viewer"]);
        let mine = roles(json!([owner(json!(["me"]), json!([]))]));
        assert_eq!(foreign_roles(&mine, None), ["user me has role x.owner"], "an unknown current user proves nothing");
    }

    /// The guarded fields of an object compare with a new one made with the create body: the body's value, else Pulp's
    /// default. Pulp's own answer for a new remote (pulpcore 3.123.1) has nothing planted.
    #[test]
    fn planted_fields_are_the_guarded_ones_that_differ_from_a_new_object() {
        let new_remote = json!({ "url": "http://up/", "policy": "immediate", "tls_validation": true, "ca_cert": null,
            "client_cert": null, "proxy_url": null, "headers": null, "sles_auth_token": null, "download_concurrency": null,
            "hidden_fields": [{ "name": "client_key", "is_set": false }, { "name": "password", "is_set": false }] });
        let body = json!({ "url": "http://other/", "name": "os" });
        assert!(planted(&new_remote, &body).is_empty(), "not guarded: url, policy, download_concurrency");
        let mut r = new_remote.clone();
        (r["tls_validation"], r["headers"], r["download_concurrency"]) = (false.into(), json!([{ "X": "1" }]), 9.into());
        r["hidden_fields"][1]["is_set"] = true.into();
        assert_eq!(planted(&r, &body), ["tls_validation is false, not true", r#"headers is [{"X":"1"}], not null"#, "password is set"]);
        r["headers"] = json!([]);
        assert_eq!(planted(&r, &body).len(), 2, "an empty list is unset");
        // A replica repository names its remote: the body's value is wanted, not Pulp's default.
        let repo = json!({ "remote": "/r/1/", "retain_repo_versions": null, "repo_config": {}, "package_signing_fingerprint": "",
            "retain_package_versions": 0 });
        assert_eq!(planted(&json!({ "retain_package_versions": 1 }), &json!({})), ["retain_package_versions is 1, not 0"]);
        assert!(planted(&repo, &json!({ "remote": "/r/1/" })).is_empty());
        assert_eq!(planted(&repo, &json!({})), [r#"remote is "/r/1/", not null"#]);
        assert_eq!(planted(&repo, &json!({ "remote": "/r/2/" })), [r#"remote is "/r/1/", not "/r/2/""#]);
        assert!(planted(&json!({ "remote": null }), &json!({ "remote": "/r/2/" })).is_empty(), "Pulp's default is fine");
        assert!(planted(&json!({}), &json!({})).is_empty(), "a field the server lacks is not compared");
    }

    /// A publication compares its publish settings with a new one: pulpcore 3.123.1's answer for a new RPM and Deb
    /// publication has nothing planted; one with the repository's `repo_config` wanted, or another signing service, has.
    /// Every publish setting of every type is guarded, so the table cannot miss one that a publish body sets.
    #[test]
    fn a_publication_compares_its_publish_settings() {
        let rpm = json!({ "pulp_href": "/pulp/api/v3/publications/rpm/rpm/1/", "checksum_type": "sha256", "metadata_checksum_type": null,
            "sqlite_metadata": false, "repo_config": {}, "compression_type": null, "layout": "nested_alphabetically" });
        assert!(planted(&rpm, &json!({ "repository_version": "/v/" })).is_empty());
        let wanted = json!({ "repo_config": { "gpgcheck": 1 } });
        assert_eq!(planted(&rpm, &wanted), [r#"repo_config is {}, not {"gpgcheck":1}"#], "fewer checks than the repository asks");
        let deb = json!({ "pulp_href": "/pulp/api/v3/publications/deb/apt/1/", "simple": false, "structured": true,
            "signing_service": "/s/9/", "publish_legacy_release_files": false, "excluded_package_metadata_fields": [],
            "layout": "nested_alphabetically" });
        assert_eq!(planted(&deb, &json!({})), [r#"signing_service is "/s/9/", not null"#]);
        // pulp_rpm 3.27 takes the checksum of the upstream metadata when neither the request nor the repository sets
        // one, and a mirror_complete sync publication has "unknown": not compared then (a request accepts only SHA-2).
        for checksum in ["sha1", "unknown", "sha512"] {
            let mut p = rpm.clone();
            p["checksum_type"] = checksum.into();
            assert!(planted(&p, &json!({})).is_empty(), "{checksum}");
        }
        assert_eq!(planted(&rpm, &json!({ "checksum_type": "sha512" })), [r#"checksum_type is "sha256", not "sha512""#]);
        let table: Vec<&str> = guarded("/publications/").into_iter().map(|(k, _)| k).collect();
        for t in [RepoType::Rpm, RepoType::File, RepoType::Deb] {
            assert!(mode_fields(t).iter().all(|k| table.contains(k)), "{t:?}");
        }
        assert!(table.iter().all(|k| [RepoType::Rpm, RepoType::File, RepoType::Deb].iter().any(|&t| mode_fields(t).contains(k))));
    }

    #[test]
    fn protected_version_rules() {
        let v = |n: u32| format!("/r/1/versions/{n}/");
        let pubs: Vec<Publication> = serde_json::from_value(json!([
            { "pulp_href": "/p/1/", "repository_version": v(1) },
            { "pulp_href": "/p/2/", "repository_version": v(2), "checkpoint": true },
            { "pulp_href": "/p/10/", "repository_version": v(10) },
            { "pulp_href": "/p/9/", "repository_version": v(9) },
        ]))
        .unwrap();
        let d = |name: &str, bind: Value| -> Distribution {
            let mut d = json!({ "pulp_href": format!("/d/{name}/"), "name": name, "base_path": name });
            d.as_object_mut().unwrap().extend(bind.as_object().unwrap().clone());
            serde_json::from_value(d).unwrap()
        };
        let why = |version: &str, ds: &[Distribution]| -> Vec<(String, &str)> {
            protecting(version, &pubs, ds).into_iter().map(|(d, w)| (d.name.clone(), w)).collect()
        };
        let pinned = [d("ver", json!({ "repository_version": v(3) })), d("pub", json!({ "publication": "/p/1/" }))];
        assert_eq!(why(&v(3), &pinned), [("ver".into(), "pinned to this version")]);
        assert_eq!(why(&v(1), &pinned), [("pub".into(), "pinned to a publication of this version")]);
        assert!(why(&v(4), &pinned).is_empty(), "nothing serves v4");

        // A checkpoint distribution protects every version with a checkpoint publication.
        let cp = [d("cp", json!({ "repository": "/r/1/", "checkpoint": true }))];
        assert_eq!(why(&v(2), &cp), [("cp".into(), "checkpoint distribution; this version has a checkpoint publication")]);
        assert!(why(&v(1), &cp).is_empty(), "v1 has no checkpoint publication");

        // A distribution that follows the repository protects its newest published version (by number: v10 > v9).
        let follow = [d("follow", json!({ "repository": "/r/1/" })), d("other", json!({ "repository": "/r/2/" }))];
        assert_eq!(why(&v(10), &follow), [("follow".into(), "follows the repository; this is its newest published version")]);
        assert!(why(&v(9), &follow).is_empty(), "an older published version");
        assert!(why(&v(11), &follow).is_empty(), "the latest version without a publication");
        assert!(why(&v(10), &cp).is_empty(), "a checkpoint distribution does not protect the newest published version");
        assert!(protecting(&v(1), &[], &follow).is_empty(), "no publication at all");
    }

    #[test]
    fn batches_fit_one_request_body() {
        let hrefs: Vec<String> = (0..60_000).map(|i| format!("/pulp/api/v3/content/deb/packages/{i:036}/")).collect();
        let b = batches(&hrefs);
        assert_eq!(b.len(), 3, "60,000 hrefs of 73 bytes");
        assert!(b.iter().all(|x| serde_json::to_string(x).unwrap().len() <= BATCH_BYTES));
        assert_eq!(b.concat(), hrefs, "every href once, in order");
        assert_eq!(batches(&hrefs[..10]).len(), 1);
        assert_eq!(batches(&[]), [&[] as &[String]], "an empty selection is still one request");
    }

    #[test]
    fn diff_reports_added_and_removed() {
        let a: BTreeSet<String> = ["x-1-1.noarch", "y-1-1.noarch"].iter().map(|s| s.to_string()).collect();
        let b: BTreeSet<String> = ["y-1-1.noarch", "z-1-1.noarch"].iter().map(|s| s.to_string()).collect();
        let d = diff(&a, &b);
        assert_eq!(d.added, vec!["z-1-1.noarch"]);
        assert_eq!(d.removed, vec!["x-1-1.noarch"]);
        assert_eq!(d.lines("v1", "v2")[0], "v1 -> v2: +1 added, -1 removed");
    }
}
