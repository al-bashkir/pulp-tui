//! pulp_container: every endpoint, schema and content type of the plugin, and the parse of a repository href.
//! A container family beside `RepoType`: the plugin has two repository kinds, two remote kinds and two
//! distribution kinds, so it does not fit the one-collection-per-type shape of `RepoType`.

use super::Capabilities;
use super::client::{Mutation, Page, PulpClient, PulpError, Result};
use super::models::{ContentType, Distribution, text};
use super::ops::{repo_of_version, short};
use serde_json::{Value, json};

/// Key of the plugin in the status `versions` list.
pub const COMPONENT: &str = "container";
/// Namespaces of a registry (`pulp_container/namespaces/`).
pub const NAMESPACES: &str = "pulp_container/namespaces/";

/// The two repository kinds of the plugin. `podman push` makes a `Sync` repository, not a `Push` one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoKind {
    Sync,
    Push,
}

/// What a kind is called: the label of its screen, the REST collection and the OpenAPI schema. One row per variant, in
/// the order of the enum.
struct Names {
    label: &'static str,
    collection: &'static str,
    schema: &'static str,
}

const fn names(label: &'static str, collection: &'static str, schema: &'static str) -> Names {
    Names { label, collection, schema }
}

const REPO_NAMES: [Names; 2] = [
    names("Container", "repositories/container/container/", "container.ContainerRepository"),
    names("Container push", "repositories/container/container-push/", "container.ContainerPushRepository"),
];
const REMOTE_NAMES: [Names; 2] = [
    names("Container", "remotes/container/container/", "container.ContainerRemote"),
    names("Pull-through", "remotes/container/pull-through/", "container.ContainerPullThroughRemote"),
];
const DIST_NAMES: [Names; 2] = [
    names("Container", "distributions/container/container/", "container.ContainerDistribution"),
    names("Pull-through", "distributions/container/pull-through/", "container.ContainerPullThroughDistribution"),
];

impl RepoKind {
    pub fn label(self) -> &'static str {
        REPO_NAMES[self as usize].label
    }
    pub fn collection(self) -> &'static str {
        REPO_NAMES[self as usize].collection
    }
    pub fn schema(self) -> &'static str {
        REPO_NAMES[self as usize].schema
    }
    /// OpenAPI path of `{repo}<action>` (for `has_operation`).
    pub fn endpoint(self, action: &str) -> String {
        match self {
            RepoKind::Sync => format!("{{container_container_repository_href}}{action}"),
            RepoKind::Push => format!("{{container_container_push_repository_href}}{action}"),
        }
    }
    /// OpenAPI path of the repair of a repository version.
    pub fn version_repair(self) -> &'static str {
        match self {
            RepoKind::Sync => "{container_container_repository_version_href}repair/",
            RepoKind::Push => "{container_container_push_repository_version_href}repair/",
        }
    }
    /// Whether Pulp repairs and deletes versions of this kind. Push repository versions are read-only: the access
    /// policy of `ContainerPushRepositoryVersionViewSet` allows only list and retrieve (2.22.8, 2.27.0, 2.30.1), though
    /// the OpenAPI lists repair and delete.
    pub fn versions_writable(self) -> bool {
        self == RepoKind::Sync
    }
    /// The kind of a repository href or a repository version href; `None` for any other href.
    pub fn from_href(href: &str) -> Option<RepoKind> {
        [RepoKind::Sync, RepoKind::Push].into_iter().find(|k| href.contains(&format!("/{}", k.collection())))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKind {
    Container,
    PullThrough,
}

impl RemoteKind {
    pub fn label(self) -> &'static str {
        REMOTE_NAMES[self as usize].label
    }
    pub fn collection(self) -> &'static str {
        REMOTE_NAMES[self as usize].collection
    }
    pub fn schema(self) -> &'static str {
        REMOTE_NAMES[self as usize].schema
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistKind {
    Container,
    PullThrough,
}

impl DistKind {
    pub fn label(self) -> &'static str {
        DIST_NAMES[self as usize].label
    }
    pub fn collection(self) -> &'static str {
        DIST_NAMES[self as usize].collection
    }
    pub fn schema(self) -> &'static str {
        DIST_NAMES[self as usize].schema
    }
    /// The base path that the marker label of pull-through distribution `d` keeps; None for a container distribution
    /// and for a row without the label (pulp_container 2.27 and older have none).
    pub fn marked_path(self, d: &Value) -> Option<&str> {
        d["pulp_labels"][PULL_THROUGH_LABEL].as_str().filter(|_| self == DistKind::PullThrough)
    }
}

/// The label in which pulp_container 2.30 keeps the base path of a pull-through distribution (`serializers.py`: it sets
/// `base_path` to a UUID). It finds the distribution of a pull by the label (`pull_through.py`), refuses a base path
/// change and `set_label`/`unset_label` of the label, but takes a PATCH of `pulp_labels` without it.
pub const PULL_THROUGH_LABEL: &str = "pulp_container.pull_through";

/// The content types of a container repository version, in the order of `CONTENT_TYPES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentKind {
    Tag,
    Manifest,
    Blob,
    Signature,
}

impl ContentKind {
    pub const ALL: [ContentKind; 4] = [ContentKind::Tag, ContentKind::Manifest, ContentKind::Blob, ContentKind::Signature];

    /// The next kind, from the last one to the first.
    pub fn next(self) -> ContentKind {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
    pub fn content_type(self) -> &'static ContentType {
        &CONTENT_TYPES[self as usize]
    }
    /// OpenAPI path of `set_label/` of a unit.
    pub fn label_endpoint(self) -> &'static str {
        match self {
            ContentKind::Tag => "{container_tag_href}set_label/",
            ContentKind::Manifest => "{container_manifest_href}set_label/",
            ContentKind::Blob => "{container_blob_href}set_label/",
            ContentKind::Signature => "{container_manifest_signature_href}set_label/",
        }
    }
}

/// In `ContentKind::ALL` order. A tag that names another manifest has another unit href, so a compare shows it changed.
pub const CONTENT_TYPES: &[ContentType] = &[
    ContentType { label: "tags", path: "content/container/tags/", fields: "name", key: |v| format!("tag {}", text(v, "name")) },
    ContentType {
        label: "manifests",
        path: "content/container/manifests/",
        fields: "digest",
        key: |v| format!("manifest {}", text(v, "digest")),
    },
    ContentType { label: "blobs", path: "content/container/blobs/", fields: "digest", key: |v| format!("blob {}", text(v, "digest")) },
    ContentType {
        label: "signatures",
        path: "content/container/signatures/",
        fields: "name",
        key: |v| format!("signature {}", text(v, "name")),
    },
];

/// All container distributions (callers match their repository bindings client-side).
pub async fn distributions(c: &PulpClient) -> Result<Vec<Distribution>> {
    c.list_all(&c.api(DistKind::Container.collection()), &[], 100_000).await
}

/// The distributions in `ds` that make Pulp refuse to delete `version` and keep it on retention (pulpcore
/// `Repository.protected_versions`; container distributions do not serve publications): pinned to it, or following its
/// repository while it is `latest`.
pub fn protecting<'a>(version: &str, latest: &str, ds: &'a [Distribution]) -> Vec<(&'a Distribution, &'static str)> {
    let repo = repo_of_version(version);
    let reason = |d: &Distribution| {
        if d.repository_version.as_deref() == Some(version) {
            Some("pinned to this version")
        } else if version == latest && d.repository.as_deref() == Some(repo.as_str()) {
            Some("follows the repository; this is its latest version")
        } else {
            None
        }
    };
    ds.iter().filter_map(|d| reason(d).map(|why| (d, why))).collect()
}

/// The distributions that protect `version`, with the reason (`protecting`, with the latest version of its repository).
pub async fn version_protection(c: &PulpClient, version: &str) -> Result<Vec<(Distribution, &'static str)>> {
    let repo: Value = c.get(&repo_of_version(version), &[("fields", "latest_version_href".into())]).await?;
    let ds = distributions(c).await?;
    Ok(protecting(version, text(&repo, "latest_version_href").as_str(), &ds).into_iter().map(|(d, why)| (d.clone(), why)).collect())
}

/// OpenAPI path of the migrate action of a push repository: pulp_container has it together with the sole-repository
/// cascade (2.30; Executor notes, cascade key).
pub const PUSH_MIGRATE: &str = "{container_container_push_repository_href}migrate/";

/// A repository that Pulp deletes together with a distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gone {
    pub kind: RepoKind,
    pub href: String,
    pub name: String,
}

/// Whether the server deletes a container repository with its only distribution (Executor notes, cascade key).
pub fn deletes_sole_repository(caps: &Capabilities) -> bool {
    caps.has_endpoint(PUSH_MIGRATE)
}

/// What Pulp deletes with distribution `d` (pulp_container `repository_deleted_with_distribution`): its push repository;
/// with `deletes_sole_repository`, also a container repository that no other distribution serves
/// (`distributions/container/container/?repository=<href>` count <= 1). None when `d` serves a version or nothing.
pub async fn deleted_with(c: &PulpClient, caps: &Capabilities, d: &Value) -> Result<Option<Gone>> {
    let Some(repo) = d["repository"].as_str().and_then(Repo::parse) else { return Ok(None) };
    if let Repo::Sync(r) = &repo {
        if !deletes_sole_repository(caps) {
            return Ok(None);
        }
        let q = [("repository", r.href().to_string()), ("fields", "pulp_href".into()), ("limit", "1".into())];
        let serving: Page<Value> = c.list(&c.api(DistKind::Container.collection()), &q).await?;
        if serving.count > 1 {
            return Ok(None);
        }
    }
    let r: Value = c.get(repo.href(), &[("fields", "name".into())]).await?;
    Ok(Some(Gone { kind: repo.kind(), href: repo.href().into(), name: text(&r, "name") }))
}

/// What Pulp deletes with a namespace: the names of its distributions and pull-through distributions, and the
/// repositories that go with those distributions (once each).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamespaceImpact {
    pub distributions: Vec<String>,
    pub pull_through: Vec<String>,
    /// Distributions that a pull-through distribution of this one lists and that are not its own (another namespace, or
    /// one that the user cannot see, by its id): Pulp deletes them with it (database cascade), but not their repositories.
    pub linked: Vec<String>,
    pub repositories: Vec<Gone>,
}

/// What Pulp deletes with namespace `ns` (pulp_container `ContainerNamespaceViewSet.destroy`): its distributions
/// (`namespace` is its href, filtered here: a pull-through list has no namespace filter), its pull-through distributions
/// (database cascade), and for each distribution what `deleted_with` names. A pull-through distribution also takes the
/// distributions it lists (`listed`): those that are not of the namespace are `linked`, and their repositories stay. A
/// row without `namespace`, or a pull-through row without `distributions`, fails the read: counting 0 would let the
/// confirm name less than Pulp deletes.
pub async fn namespace_impact(c: &PulpClient, caps: &Capabilities, ns: &Value) -> Result<NamespaceImpact> {
    let href = text(ns, "pulp_href");
    let mut impact = NamespaceImpact::default();
    let made = match caps.has_endpoint(DistKind::PullThrough.collection()) {
        true => pull_through_in(c, &href, &mut impact).await?,
        false => vec![],
    };
    if caps.has_endpoint(DistKind::Container.collection()) {
        distributions_in(c, caps, &href, &made, &mut impact).await?;
    }
    Ok(impact)
}

/// Whether distribution row `d` belongs to the namespace `href`. A row without `namespace` is an error.
fn in_namespace(d: &Value, href: &str) -> Result<bool> {
    let owner = d.get("namespace");
    Ok(*owner.ok_or_else(|| PulpError::Decode(format!("distribution {} has no namespace field", text(d, "name"))))? == *href)
}

/// The hrefs in the list of pull-through distribution `d`: the distributions of its pulls and the ones that a user
/// linked to it, in any namespace; Pulp deletes them with it (`ContainerDistribution.pull_through_distribution`,
/// CASCADE). A row without `distributions` is an error: counting 0 would let a confirm name less than Pulp deletes.
fn listed(d: &Value) -> Result<Vec<String>> {
    let Some(list) = d["distributions"].as_array() else {
        return Err(PulpError::Decode(format!("pull-through distribution {} has no distributions field", text(d, "name"))));
    };
    Ok(list.iter().filter_map(Value::as_str).map(String::from).collect())
}

/// The names of the distributions `hrefs` in the container distribution rows `rows`; one that is not there (the user
/// cannot see it, but Pulp deletes it all the same) by its id.
fn names_of(hrefs: &[String], rows: &[Value]) -> Vec<String> {
    let name = |h: &String| rows.iter().find(|r| r["pulp_href"] == h.as_str()).map(|r| text(r, "name"));
    hrefs.iter().map(|h| name(h).unwrap_or_else(|| short(h))).collect()
}

/// The names of the distributions that Pulp deletes with pull-through distribution `d` (`listed`), from one read of
/// the container distributions.
pub async fn pull_through_impact(c: &PulpClient, d: &Value) -> Result<Vec<String>> {
    let hrefs = listed(d)?;
    if hrefs.is_empty() {
        return Ok(vec![]);
    }
    let q = [("fields", "pulp_href,name".to_string())];
    let rows: Vec<Value> = c.list_all(&c.api(DistKind::Container.collection()), &q, 100_000).await?;
    Ok(names_of(&hrefs, &rows))
}

/// Add the pull-through distributions of namespace `href` to `impact`; return the hrefs that they list (`listed`).
async fn pull_through_in(c: &PulpClient, href: &str, impact: &mut NamespaceImpact) -> Result<Vec<String>> {
    let q = [("fields", "name,namespace,distributions".to_string())];
    let hubs: Vec<Value> = c.list_all(&c.api(DistKind::PullThrough.collection()), &q, 100_000).await?;
    let mut made = vec![];
    for d in &hubs {
        if !in_namespace(d, href)? {
            continue;
        }
        made.extend(listed(d)?);
        impact.pull_through.push(text(d, "name"));
    }
    Ok(made)
}

/// Add the container distributions of namespace `href` and the repositories that go with them to `impact`, and as
/// `linked` each href of `made` that is not one of them: in another namespace, or one that the user cannot see.
async fn distributions_in(c: &PulpClient, caps: &Capabilities, href: &str, made: &[String], impact: &mut NamespaceImpact) -> Result<()> {
    let q = [("fields", "pulp_href,name,namespace,repository".to_string())];
    let rows = c.list_all::<Value>(&c.api(DistKind::Container.collection()), &q, 100_000).await?;
    let mut own = vec![];
    for d in &rows {
        if in_namespace(d, href)? {
            own.push(text(d, "pulp_href"));
            impact.distributions.push(text(d, "name"));
            let gone = deleted_with(c, caps, d).await?;
            impact.repositories.extend(gone.filter(|g| !impact.repositories.iter().any(|r| r.href == g.href)));
        }
    }
    let linked: Vec<String> = made.iter().filter(|h| !own.contains(h)).cloned().collect();
    impact.linked = names_of(&linked, &rows);
    Ok(())
}

/// Href of a `Sync` repository. Only `Repo::parse` makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRepo(String);

/// Href of a `Push` repository. Only `Repo::parse` makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRepo(String);

impl SyncRepo {
    pub fn href(&self) -> &str {
        &self.0
    }
}

impl PushRepo {
    pub fn href(&self) -> &str {
        &self.0
    }
}

/// Where a copy takes its content from (hrefs): the latest version of a repository, or one version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyFrom {
    Repository(String),
    Version(String),
}

impl CopyFrom {
    /// The body of a copy request: the source, then each list that is not empty.
    fn body(&self, lists: &[(&str, &[String])]) -> Value {
        let mut body = match self {
            CopyFrom::Repository(r) => json!({ "source_repository": r }),
            CopyFrom::Version(v) => json!({ "source_repository_version": v }),
        };
        for (key, list) in lists.iter().filter(|(_, l)| !l.is_empty()) {
            body[key] = (*list).into();
        }
        body
    }

    /// The source as Pulp takes it: `source_repository` takes container repositories only (`CopySerializer` of
    /// 2.22.8, 2.27.0 and 2.30.1), so the latest of a push repository goes as its latest version.
    async fn for_pulp(&self, c: &PulpClient) -> Result<CopyFrom> {
        match self {
            CopyFrom::Repository(r) if RepoKind::from_href(r) == Some(RepoKind::Push) => {
                let repo: Value = c.get(r, &[("fields", "latest_version_href".into())]).await?;
                Ok(CopyFrom::Version(text(&repo, "latest_version_href")))
            }
            from => Ok(from.clone()),
        }
    }
}

/// A request to a sync repository that runs a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    /// `remote`: its href, None = the default remote of the repository. `signed_only`: None = the server default.
    Sync { remote: Option<String>, mirror: bool, signed_only: Option<bool> },
    /// Add the units (hrefs) in a new version, each with the content that it needs.
    Add(Vec<String>),
    /// Remove the units (hrefs) in a new version, with the content that only they use.
    Remove(Vec<String>),
    /// Copy the tags `names` (empty = all) of the source, with their manifests.
    CopyTags { names: Vec<String>, from: CopyFrom },
    /// Copy the manifests of the source with these `digests` and `media_types` (empty = all).
    CopyManifests { digests: Vec<String>, media_types: Vec<String>, from: CopyFrom },
}

impl SyncAction {
    /// The path after the repository href, and the JSON body: only the options that are set.
    pub fn request(&self) -> (&'static str, Value) {
        match self {
            SyncAction::Sync { remote, mirror, signed_only } => {
                let mut body = json!({ "mirror": mirror });
                if let Some(r) = remote {
                    body["remote"] = r.as_str().into();
                }
                if let Some(s) = signed_only {
                    body["signed_only"] = (*s).into();
                }
                ("sync/", body)
            }
            SyncAction::Add(units) => ("add/", json!({ "content_units": units })),
            SyncAction::Remove(units) => ("remove/", json!({ "content_units": units })),
            SyncAction::CopyTags { names, from } => ("copy_tags/", from.body(&[("names", names)])),
            SyncAction::CopyManifests { digests, media_types, from } => {
                ("copy_manifests/", from.body(&[("digests", digests), ("media_types", media_types)]))
            }
        }
    }
}

/// POST `request` (the path after the repository href, and the body) to repository `href`.
async fn post_to(c: &PulpClient, href: &str, (path, body): (&str, Value)) -> Result<Mutation> {
    c.post(&format!("{href}{path}"), &body).await
}

pub async fn send_sync(c: &PulpClient, repo: &SyncRepo, a: &SyncAction) -> Result<Mutation> {
    let mut a = a.clone();
    if let SyncAction::CopyTags { from, .. } | SyncAction::CopyManifests { from, .. } = &mut a {
        *from = from.for_pulp(c).await?;
    }
    post_to(c, repo.href(), a.request()).await
}

/// A request to a repository of either kind that makes a new version from its latest version, in a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Tag manifest `digest` as `tag`; a tag of that name on another manifest moves to it.
    Tag {
        tag: String,
        digest: String,
    },
    Untag {
        tag: String,
    },
    Sign(Sign),
}

/// A sign request: only the options that are set go to Pulp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sign {
    /// Href of the manifest signing service; None = the one of the repository.
    pub service: Option<String>,
    /// The base path that the signatures are made for; Pulp refuses it when exactly one distribution serves the repository.
    pub future_base_path: Option<String>,
    /// Empty = all tags.
    pub tags: Vec<String>,
}

impl Action {
    pub fn request(&self) -> (&'static str, Value) {
        match self {
            Action::Tag { tag, digest } => ("tag/", json!({ "tag": tag, "digest": digest })),
            Action::Untag { tag } => ("untag/", json!({ "tag": tag })),
            Action::Sign(s) => {
                let mut body = json!({});
                if let Some(v) = &s.service {
                    body["manifest_signing_service"] = v.as_str().into();
                }
                if let Some(v) = &s.future_base_path {
                    body["future_base_path"] = v.as_str().into();
                }
                if !s.tags.is_empty() {
                    body["tags_list"] = s.tags.clone().into();
                }
                ("sign/", body)
            }
        }
    }
}

/// A request that only a push repository has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushAction {
    /// The manifest, its tags and signatures, and the blobs and manifests that nothing else in the version uses.
    RemoveImage { digest: String },
    /// The signatures that `key_id` made, in a new version.
    RemoveSignatures { key_id: String },
}

impl PushAction {
    pub fn request(&self) -> (&'static str, Value) {
        match self {
            PushAction::RemoveImage { digest } => ("remove_image/", json!({ "digest": digest })),
            PushAction::RemoveSignatures { key_id } => ("remove_signatures/", json!({ "signed_with_key_id": key_id })),
        }
    }
}

pub async fn send(c: &PulpClient, repo: &Repo, a: &Action) -> Result<Mutation> {
    post_to(c, repo.href(), a.request()).await
}

pub async fn send_push(c: &PulpClient, repo: &PushRepo, a: &PushAction) -> Result<Mutation> {
    post_to(c, repo.href(), a.request()).await
}

/// A container repository whose kind is known: parse the href once, then match on the kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Repo {
    Sync(SyncRepo),
    Push(PushRepo),
}

impl Repo {
    /// A repository href only: a version href is refused, so `{href}sync/` and `{href}tag/` stay valid URLs.
    pub fn parse(href: &str) -> Option<Repo> {
        if href.contains("/versions/") {
            return None;
        }
        Some(match RepoKind::from_href(href)? {
            RepoKind::Sync => Repo::Sync(SyncRepo(href.to_string())),
            RepoKind::Push => Repo::Push(PushRepo(href.to_string())),
        })
    }
    pub fn href(&self) -> &str {
        match self {
            Repo::Sync(r) => r.href(),
            Repo::Push(r) => r.href(),
        }
    }
    pub fn kind(&self) -> RepoKind {
        match self {
            Repo::Sync(_) => RepoKind::Sync,
            Repo::Push(_) => RepoKind::Push,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn container_hrefs_parse_once_into_their_kind() {
        let sync = "/pulp/api/v3/repositories/container/container/0190ab/";
        let push = "/pulp/api/v3/repositories/container/container-push/0190cd/";
        assert_eq!(RepoKind::from_href(sync), Some(RepoKind::Sync));
        assert_eq!(RepoKind::from_href(&format!("{push}versions/2/")), Some(RepoKind::Push));
        for other in [
            "/pulp/api/v3/remotes/container/container/1/",
            "/pulp/api/v3/distributions/container/container/1/",
            "/pulp/api/v3/content/container/tags/1/",
            "/pulp/api/v3/repositories/rpm/rpm/1/",
        ] {
            assert_eq!(RepoKind::from_href(other), None, "{other}");
            assert!(Repo::parse(other).is_none(), "{other}");
        }
        assert!(matches!(Repo::parse(push), Some(Repo::Push(_))));
        for version in [format!("{sync}versions/1/"), format!("{push}versions/2/")] {
            assert!(Repo::parse(&version).is_none(), "a version href is not a repository: {version}");
        }
        assert_eq!(Repo::parse(sync).map(|r| (r.kind(), r.href().to_string())), Some((RepoKind::Sync, sync.to_string())));
        assert_eq!(crate::pulp::RepoType::from_href(sync), None);
    }

    #[test]
    fn container_collections_and_schemas_are_the_servers() {
        let repo = |k: RepoKind| (k.label(), k.collection(), k.schema(), k.endpoint("tag/"), k.version_repair());
        assert_eq!(
            repo(RepoKind::Sync),
            (
                "Container",
                "repositories/container/container/",
                "container.ContainerRepository",
                "{container_container_repository_href}tag/".to_string(),
                "{container_container_repository_version_href}repair/"
            )
        );
        assert_eq!(
            repo(RepoKind::Push),
            (
                "Container push",
                "repositories/container/container-push/",
                "container.ContainerPushRepository",
                "{container_container_push_repository_href}tag/".to_string(),
                "{container_container_push_repository_version_href}repair/"
            )
        );
        let remote = |k: RemoteKind| (k.label(), k.collection(), k.schema());
        assert_eq!(remote(RemoteKind::Container), ("Container", "remotes/container/container/", "container.ContainerRemote"));
        assert_eq!(
            remote(RemoteKind::PullThrough),
            ("Pull-through", "remotes/container/pull-through/", "container.ContainerPullThroughRemote")
        );
        let dist = |k: DistKind| (k.label(), k.collection(), k.schema());
        assert_eq!(dist(DistKind::Container), ("Container", "distributions/container/container/", "container.ContainerDistribution"));
        assert_eq!(
            dist(DistKind::PullThrough),
            ("Pull-through", "distributions/container/pull-through/", "container.ContainerPullThroughDistribution")
        );
        let content = |k: ContentKind| {
            let t = k.content_type();
            (t.label, t.path, t.fields, k.label_endpoint())
        };
        assert_eq!(content(ContentKind::Tag), ("tags", "content/container/tags/", "name", "{container_tag_href}set_label/"));
        assert_eq!(
            content(ContentKind::Manifest),
            ("manifests", "content/container/manifests/", "digest", "{container_manifest_href}set_label/")
        );
        assert_eq!(content(ContentKind::Blob), ("blobs", "content/container/blobs/", "digest", "{container_blob_href}set_label/"));
        assert_eq!(
            content(ContentKind::Signature),
            ("signatures", "content/container/signatures/", "name", "{container_manifest_signature_href}set_label/")
        );
        assert_eq!((COMPONENT, NAMESPACES), ("container", "pulp_container/namespaces/"));
    }

    #[test]
    fn container_versions_are_protected_by_pins_and_by_following_the_latest() {
        let repo = "/pulp/api/v3/repositories/container/container/1/";
        let v = |n: u32| format!("{repo}versions/{n}/");
        let d = |name: &str, k: &str, h: String| -> Distribution {
            serde_json::from_value(json!({ "pulp_href": "/d/", "name": name, "base_path": name, k: h })).unwrap()
        };
        let ds = [d("A", "repository_version", v(1)), d("B", "repository", repo.into())];
        let why = |n: u32| protecting(&v(n), &v(3), &ds).into_iter().map(|(d, why)| format!("{}: {why}", d.name)).collect::<Vec<_>>();
        assert_eq!(why(1), ["A: pinned to this version"]);
        assert_eq!(why(3), ["B: follows the repository; this is its latest version"]);
        assert!(why(2).is_empty());
    }

    #[test]
    fn container_content_keys_name_the_type_and_the_unit() {
        let key = |k: ContentKind, v: Value| (k.content_type().key)(&v);
        assert_eq!(key(ContentKind::Tag, json!({ "name": "latest" })), "tag latest");
        assert_eq!(key(ContentKind::Manifest, json!({ "digest": "sha256:ab" })), "manifest sha256:ab");
        assert_eq!(key(ContentKind::Blob, json!({ "digest": "sha256:cd" })), "blob sha256:cd");
        assert_eq!(key(ContentKind::Signature, json!({ "name": "sha256:ab@sig" })), "signature sha256:ab@sig");
        assert_eq!(CONTENT_TYPES.iter().map(|c| c.path).collect::<Vec<_>>(), ContentKind::ALL.map(|k| k.content_type().path));
        assert_eq!((ContentKind::Tag.next(), ContentKind::Signature.next()), (ContentKind::Manifest, ContentKind::Tag));
    }

    #[test]
    fn tag_untag_and_remove_image_requests() {
        assert_eq!(
            Action::Tag { tag: "v1".into(), digest: "sha256:ab".into() }.request(),
            ("tag/", json!({ "tag": "v1", "digest": "sha256:ab" }))
        );
        assert_eq!(Action::Untag { tag: "v1".into() }.request(), ("untag/", json!({ "tag": "v1" })));
        assert_eq!(PushAction::RemoveImage { digest: "sha256:ab".into() }.request(), ("remove_image/", json!({ "digest": "sha256:ab" })));
    }

    #[test]
    fn sync_request_sends_mirror_and_only_the_set_options() {
        let sync = |remote: Option<&str>, mirror, signed_only| SyncAction::Sync { remote: remote.map(Into::into), mirror, signed_only };
        assert_eq!(
            sync(Some("/r/"), true, Some(true)).request(),
            ("sync/", json!({ "remote": "/r/", "mirror": true, "signed_only": true }))
        );
        assert_eq!(sync(None, false, None).request(), ("sync/", json!({ "mirror": false })));
    }

    #[test]
    fn add_remove_and_copy_requests() {
        let units = vec!["/c/1/".to_string(), "/c/2/".to_string()];
        assert_eq!(SyncAction::Add(units.clone()).request(), ("add/", json!({ "content_units": ["/c/1/", "/c/2/"] })));
        assert_eq!(SyncAction::Remove(units).request(), ("remove/", json!({ "content_units": ["/c/1/", "/c/2/"] })));
        let repo = || CopyFrom::Repository("/pulp/api/v3/repositories/container/container/1/".into());
        let version = || CopyFrom::Version("/pulp/api/v3/repositories/container/container/2/versions/4/".into());
        let tags = |names: &[&str], from| SyncAction::CopyTags { names: names.iter().map(|n| n.to_string()).collect(), from };
        assert_eq!(
            tags(&[], repo()).request(),
            ("copy_tags/", json!({ "source_repository": "/pulp/api/v3/repositories/container/container/1/" }))
        );
        assert_eq!(
            tags(&["1", "latest"], version()).request(),
            (
                "copy_tags/",
                json!({ "source_repository_version": "/pulp/api/v3/repositories/container/container/2/versions/4/", "names": ["1", "latest"] })
            )
        );
        let manifests = |digests: &[&str], types: &[&str], from| SyncAction::CopyManifests {
            digests: digests.iter().map(|n| n.to_string()).collect(),
            media_types: types.iter().map(|n| n.to_string()).collect(),
            from,
        };
        assert_eq!(
            manifests(&[], &[], repo()).request(),
            ("copy_manifests/", json!({ "source_repository": "/pulp/api/v3/repositories/container/container/1/" }))
        );
        assert_eq!(
            manifests(&["sha256:ab"], &["application/vnd.oci.image.manifest.v1+json"], version()).request(),
            (
                "copy_manifests/",
                json!({
                    "source_repository_version": "/pulp/api/v3/repositories/container/container/2/versions/4/",
                    "digests": ["sha256:ab"],
                    "media_types": ["application/vnd.oci.image.manifest.v1+json"]
                })
            )
        );
    }

    #[test]
    fn sign_and_remove_signatures_requests() {
        let sign = |service: Option<&str>, future_base_path: Option<&str>, tags: &[&str]| {
            Action::Sign(Sign {
                service: service.map(Into::into),
                future_base_path: future_base_path.map(Into::into),
                tags: tags.iter().map(|t| t.to_string()).collect(),
            })
        };
        assert_eq!(sign(None, None, &[]).request(), ("sign/", json!({})));
        assert_eq!(
            sign(Some("/s/1/"), Some("ns/web"), &["1", "latest"]).request(),
            ("sign/", json!({ "manifest_signing_service": "/s/1/", "future_base_path": "ns/web", "tags_list": ["1", "latest"] }))
        );
        assert_eq!(sign(Some("/s/1/"), None, &[]).request(), ("sign/", json!({ "manifest_signing_service": "/s/1/" })));
        assert_eq!(
            PushAction::RemoveSignatures { key_id: "0xAB".into() }.request(),
            ("remove_signatures/", json!({ "signed_with_key_id": "0xAB" }))
        );
    }
}
