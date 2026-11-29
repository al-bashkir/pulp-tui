//! pulp_container screens: repositories, remotes, distributions, namespaces and the content of a version.

use super::kinds::{Act, Col, Kind, Source, col, masked_url, repo_columns, s, short, ts};
use crate::pulp::container::{self, ContentKind, DistKind, RemoteKind, RepoKind};
use crate::pulp::{Capabilities, Feature, PulpError, RepoType};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum ContainerScreen {
    Repos(RepoKind),
    Remotes(RemoteKind),
    Distributions(DistKind),
    Namespaces,
    /// The units of one type in the repository version `version` (href).
    Content {
        version: String,
        kind: ContentKind,
    },
}

/// What a container picker lists; its value is the object's `pulp_href`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ContainerPick {
    Repos,
    Remotes(RemoteKind),
    Distributions,
}

use ContainerScreen as C;

impl ContainerScreen {
    pub fn title(&self) -> String {
        match self {
            C::Repos(RepoKind::Sync) => "Container Repositories  [t: push repositories]".into(),
            C::Repos(RepoKind::Push) => "Container Push Repositories  [t: sync repositories]".into(),
            C::Remotes(k) => format!("{} Remotes  [t: toggle type]", k.label()),
            C::Distributions(k) => format!("{} Distributions  [t: toggle type]", k.label()),
            C::Namespaces => "Container Namespaces".into(),
            C::Content { version, kind } => format!("Container {} of {}  [t: type]", kind.content_type().label, short(version)),
        }
    }

    /// The plugin first, then the endpoint of the screen.
    pub fn unsupported(&self, caps: &Capabilities) -> Option<String> {
        if let Err(e) = caps.require(Feature::Container) {
            return Some(e.to_string());
        }
        let (path, ..) = self.source();
        let what = match self {
            C::Repos(k) => format!("{} repositories", k.label()),
            C::Remotes(k) => format!("{} remotes", k.label()),
            C::Distributions(k) => format!("{} distributions", k.label()),
            C::Namespaces => "Container namespaces".into(),
            C::Content { kind, .. } => format!("Container {}", kind.content_type().label),
        };
        (!caps.has_endpoint(&path)).then(|| PulpError::Unsupported(format!("{what} ({path})")).to_string())
    }

    /// The second kind of each pair; after the pull-through remotes and distributions the cycle is back at RPM.
    pub fn toggle(&self) -> Option<Kind> {
        Some(match self {
            C::Repos(RepoKind::Sync) => Kind::Container(C::Repos(RepoKind::Push)),
            C::Repos(RepoKind::Push) => Kind::Container(C::Repos(RepoKind::Sync)),
            C::Remotes(RemoteKind::Container) => Kind::Container(C::Remotes(RemoteKind::PullThrough)),
            C::Remotes(RemoteKind::PullThrough) => Kind::Remotes(RepoType::Rpm, false),
            C::Distributions(DistKind::Container) => Kind::Container(C::Distributions(DistKind::PullThrough)),
            C::Distributions(DistKind::PullThrough) => Kind::Distributions(RepoType::Rpm),
            C::Content { version, kind } => Kind::Container(C::Content { version: version.clone(), kind: kind.next() }),
            C::Namespaces => return None,
        })
    }

    pub fn source(&self) -> Source {
        let by_name = |path: &str| (path.to_string(), vec![("ordering", "name".to_string())], Some("name__icontains"));
        match self {
            C::Repos(k) => by_name(k.collection()),
            C::Remotes(k) => by_name(k.collection()),
            C::Distributions(k) => by_name(k.collection()),
            C::Namespaces => by_name(container::NAMESPACES),
            C::Content { version, kind } => {
                // The API filters tags on the exact name, manifests and blobs on the exact digest.
                let (ordering, search) = match kind {
                    ContentKind::Tag => ("name", "name"),
                    ContentKind::Manifest | ContentKind::Blob => ("digest", "digest"),
                    ContentKind::Signature => ("name", "name__contains"),
                };
                let q = vec![("repository_version", version.clone()), ("ordering", ordering.to_string())];
                (kind.content_type().path.to_string(), q, Some(search))
            }
        }
    }

    pub fn columns(&self) -> Vec<Col> {
        let name = || col("name", 28, |v| s(v, "name"));
        match self {
            C::Repos(_) => repo_columns(),
            C::Remotes(RemoteKind::Container) => vec![
                name(),
                col("upstream", 24, |v| s(v, "upstream_name")),
                col("policy", 10, |v| s(v, "policy")),
                col("url", 40, |v| masked_url(v, "url")),
            ],
            C::Remotes(RemoteKind::PullThrough) => vec![
                name(),
                col("policy", 10, |v| s(v, "policy")),
                col("url", 40, |v| masked_url(v, "url")),
                col("includes", 24, |v| {
                    v["includes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
                }),
            ],
            C::Distributions(DistKind::Container) => vec![
                name(),
                col("base_path", 26, |v| s(v, "base_path")),
                col("repository", 14, |v| short(v["repository"].as_str().or(v["repository_version"].as_str()).unwrap_or_default())),
                col("registry_path", 40, |v| s(v, "registry_path")),
            ],
            // `in list`: the distributions in its list (made by its pulls or linked to it); Pulp deletes them with it.
            C::Distributions(DistKind::PullThrough) => vec![
                name(),
                col("base_path", 26, |v| DistKind::PullThrough.marked_path(v).map_or_else(|| s(v, "base_path"), String::from)),
                col("remote", 13, |v| short(&s(v, "remote"))),
                col("in list", 7, |v| v["distributions"].as_array().map(|a| a.len().to_string()).unwrap_or_default()),
            ],
            C::Namespaces => vec![name(), col("created", 19, |v| ts(v, "pulp_created"))],
            C::Content { kind, .. } => content_columns(*kind),
        }
    }

    pub fn actions(&self) -> Vec<Act> {
        use Act::*;
        match self {
            C::Repos(RepoKind::Sync) => {
                vec![Versions, Content, Sync, SyncHistory, CopyContent, Sign, Create, Edit, Delete, ObjectRoles, Inspect]
            }
            // Pulp makes a push repository on the first push and removes it with its distribution.
            C::Repos(RepoKind::Push) => vec![Versions, Content, Sign, RemoveSignatures, Edit, ObjectRoles, Inspect],
            C::Remotes(_) | C::Distributions(_) => vec![Create, Edit, Delete, ObjectRoles, Inspect],
            // Pulp has no PATCH for a namespace.
            C::Namespaces => vec![Create, Delete, ObjectRoles, Inspect],
            C::Content { version, kind } => content_actions(version, *kind),
        }
    }
}

fn content_columns(kind: ContentKind) -> Vec<Col> {
    match kind {
        ContentKind::Tag => vec![
            col("name", 28, |v| s(v, "name")),
            col("manifest", 13, |v| short(&s(v, "tagged_manifest"))),
            col("created", 19, |v| ts(v, "pulp_created")),
        ],
        ContentKind::Manifest => vec![
            col("digest", 19, |v| s(v, "digest").chars().take(19).collect()),
            col("media_type", 50, |v| s(v, "media_type")),
            col("architecture", 12, |v| s(v, "architecture")),
        ],
        ContentKind::Blob => vec![col("digest", 71, |v| s(v, "digest")), col("created", 19, |v| ts(v, "pulp_created"))],
        ContentKind::Signature => {
            vec![col("name", 50, |v| s(v, "name")), col("key_id", 18, |v| s(v, "key_id")), col("type", 10, |v| s(v, "type"))]
        }
    }
}

/// The actions on the units of `kind` in the repository version `version`.
fn content_actions(version: &str, kind: ContentKind) -> Vec<Act> {
    use Act::*;
    let repo = RepoKind::from_href(version);
    let mut acts = match (kind, repo) {
        (ContentKind::Tag, _) => vec![Inspect, Untag, Labels],
        // Remove image: only a push repository has `remove_image/`.
        (ContentKind::Manifest, Some(RepoKind::Push)) => vec![Inspect, Tag, RemoveImage, Labels],
        (ContentKind::Manifest, _) => vec![Inspect, Tag, Labels],
        (ContentKind::Blob | ContentKind::Signature, _) => vec![Inspect, Labels],
    };
    // Only a sync repository has `add/` and `remove/`; blobs and signatures go with their manifests.
    if repo == Some(RepoKind::Sync) && matches!(kind, ContentKind::Tag | ContentKind::Manifest) {
        acts.extend([RemoveContent, AddToRepo]);
    }
    acts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pulp::container::{ContentKind, DistKind, RemoteKind, RepoKind};
    use crate::pulp::{Capabilities, RepoType};
    use crate::tui::kinds::{Act, Kind, NAV};
    use serde_json::json;

    const SYNC_V: &str = "/pulp/api/v3/repositories/container/container/0190abcd-1234/versions/1/";
    const PUSH_V: &str = "/pulp/api/v3/repositories/container/container-push/0190cdef-5678/versions/2/";

    fn screens() -> Vec<ContainerScreen> {
        use ContainerScreen as C;
        let mut out = vec![
            C::Repos(RepoKind::Sync),
            C::Repos(RepoKind::Push),
            C::Remotes(RemoteKind::Container),
            C::Remotes(RemoteKind::PullThrough),
            C::Distributions(DistKind::Container),
            C::Distributions(DistKind::PullThrough),
            C::Namespaces,
        ];
        for v in [SYNC_V, PUSH_V] {
            out.extend(ContentKind::ALL.map(|kind| C::Content { version: v.into(), kind }));
        }
        out
    }

    #[test]
    fn container_screens_are_in_nav_and_t_cycles_into_and_out_of_them() {
        use ContainerScreen as C;
        assert!(NAV.iter().any(|(_, l, k)| *l == "Container Repos" && *k == Kind::Container(C::Repos(RepoKind::Sync))));
        assert!(NAV.iter().any(|(_, l, k)| *l == "Namespaces" && *k == Kind::Container(C::Namespaces)));
        let cycle = |start: Kind| std::iter::successors(Some(start.clone()), |k| k.toggle().filter(|n| *n != start)).collect::<Vec<_>>();
        assert_eq!(
            cycle(Kind::Distributions(RepoType::Rpm)),
            [
                Kind::Distributions(RepoType::Rpm),
                Kind::Distributions(RepoType::File),
                Kind::Distributions(RepoType::Deb),
                Kind::Container(C::Distributions(DistKind::Container)),
                Kind::Container(C::Distributions(DistKind::PullThrough))
            ]
        );
        assert_eq!(cycle(Kind::Remotes(RepoType::Rpm, false)).len(), 7, "RPM, ULN, File, Git, Deb, Container, Pull-through");
        assert_eq!(Kind::Publications(RepoType::Deb).toggle(), Some(Kind::Publications(RepoType::Rpm)));
        assert_eq!(Kind::Acs(RepoType::Deb).toggle(), Some(Kind::Acs(RepoType::Rpm)));
        assert_eq!(Kind::Container(C::Repos(RepoKind::Push)).toggle(), Some(Kind::Container(C::Repos(RepoKind::Sync))));
        assert_eq!(Kind::Container(C::Repos(RepoKind::Sync)).toggle(), Some(Kind::Container(C::Repos(RepoKind::Push))));
        let tags = C::Content { version: SYNC_V.into(), kind: ContentKind::Tag };
        let kinds = std::iter::successors(Some(tags.clone()), |c| match c.toggle() {
            Some(Kind::Container(n)) if n != tags => Some(n),
            _ => None,
        });
        assert_eq!(
            kinds.map(|c| c.title()).collect::<Vec<_>>(),
            [
                "Container tags of 0190abcd@v1  [t: type]",
                "Container manifests of 0190abcd@v1  [t: type]",
                "Container blobs of 0190abcd@v1  [t: type]",
                "Container signatures of 0190abcd@v1  [t: type]"
            ]
        );
        assert_eq!(Kind::Container(C::Namespaces).toggle(), None);
    }

    #[test]
    fn container_titles_say_what_t_shows() {
        let titles: Vec<String> = screens().iter().take(7).map(ContainerScreen::title).collect();
        assert_eq!(
            titles,
            [
                "Container Repositories  [t: push repositories]",
                "Container Push Repositories  [t: sync repositories]",
                "Container Remotes  [t: toggle type]",
                "Pull-through Remotes  [t: toggle type]",
                "Container Distributions  [t: toggle type]",
                "Pull-through Distributions  [t: toggle type]",
                "Container Namespaces"
            ]
        );
    }

    #[test]
    fn container_screens_need_the_plugin_and_their_endpoint() {
        let k = Kind::Container(ContainerScreen::Remotes(RemoteKind::PullThrough));
        let mut caps = Capabilities::default();
        caps.paths.insert("status/".into());
        assert_eq!(k.unsupported(&caps).as_deref(), Some("not supported by this server: pulp_container plugin"));
        caps.versions.insert("container".into(), "2.30.1".into());
        assert_eq!(
            k.unsupported(&caps).as_deref(),
            Some("not supported by this server: Pull-through remotes (remotes/container/pull-through/)")
        );
        caps.paths.insert("remotes/container/pull-through/".into());
        assert_eq!(k.unsupported(&caps), None);
        let ns = Kind::Container(ContainerScreen::Namespaces);
        assert_eq!(
            ns.unsupported(&caps).as_deref(),
            Some("not supported by this server: Container namespaces (pulp_container/namespaces/)")
        );
    }

    #[test]
    fn container_lists_read_their_collections_and_show_the_registry_path() {
        use ContainerScreen as C;
        let q = |o: &str| vec![("repository_version", SYNC_V.to_string()), ("ordering", o.to_string())];
        let content = |kind| C::Content { version: SYNC_V.into(), kind }.source();
        assert_eq!(content(ContentKind::Tag), ("content/container/tags/".into(), q("name"), Some("name")));
        assert_eq!(content(ContentKind::Manifest), ("content/container/manifests/".into(), q("digest"), Some("digest")));
        assert_eq!(content(ContentKind::Blob), ("content/container/blobs/".into(), q("digest"), Some("digest")));
        assert_eq!(content(ContentKind::Signature), ("content/container/signatures/".into(), q("name"), Some("name__contains")));
        let by_name = vec![("ordering", "name".to_string())];
        let paths: Vec<_> = screens().iter().take(7).map(C::source).collect();
        assert_eq!(
            paths,
            [
                "repositories/container/container/",
                "repositories/container/container-push/",
                "remotes/container/container/",
                "remotes/container/pull-through/",
                "distributions/container/container/",
                "distributions/container/pull-through/",
                "pulp_container/namespaces/"
            ]
            .map(|p| (p.to_string(), by_name.clone(), Some("name__icontains")))
        );

        let cells = |c: C, row: serde_json::Value| c.columns().iter().map(|col| (col.title, (col.get)(&row))).collect::<Vec<_>>();
        let repo = "/pulp/api/v3/repositories/container/container/0190abcd-1234/";
        let dist = json!({ "name": "web", "base_path": "ns/web", "repository": repo, "registry_path": "127.0.0.1:8080/ns/web" });
        assert_eq!(
            cells(C::Distributions(DistKind::Container), dist),
            [
                ("name", "web".into()),
                ("base_path", "ns/web".into()),
                ("repository", "0190abcd-1234".into()),
                ("registry_path", "127.0.0.1:8080/ns/web".into())
            ]
        );
        let pinned = json!({ "repository_version": SYNC_V });
        assert_eq!(cells(C::Distributions(DistKind::Container), pinned)[2].1, "0190abcd@v1");
        let pull = json!({ "name": "hub", "base_path": "hub", "remote": "/pulp/api/v3/remotes/container/pull-through/0190eeee-1/",
            "distributions": ["/d/1/", "/d/2/"] });
        assert_eq!(
            cells(C::Distributions(DistKind::PullThrough), pull),
            [("name", "hub".into()), ("base_path", "hub".into()), ("remote", "0190eeee-1".into()), ("in list", "2".into())]
        );
        // pulp_container 2.30 keeps the base path in a label and sets `base_path` to a UUID.
        let marked = json!({ "base_path": "6f1c-uuid", "pulp_labels": { "pulp_container.pull_through": "hub" } });
        assert_eq!(cells(C::Distributions(DistKind::PullThrough), marked)[1], ("base_path", "hub".into()));
        let remote = json!({ "name": "fedora", "upstream_name": "fedora/fedora", "policy": "on_demand",
            "url": "https://u:p@registry.example/", "includes": ["latest", "4*"] });
        assert_eq!(
            cells(C::Remotes(RemoteKind::Container), remote.clone()),
            [
                ("name", "fedora".into()),
                ("upstream", "fedora/fedora".into()),
                ("policy", "on_demand".into()),
                ("url", "https://•••@registry.example/".into())
            ]
        );
        assert_eq!(
            cells(C::Remotes(RemoteKind::PullThrough), remote),
            [
                ("name", "fedora".into()),
                ("policy", "on_demand".into()),
                ("url", "https://•••@registry.example/".into()),
                ("includes", "latest, 4*".into())
            ]
        );
        let created = "2026-11-29T10:00:00.123Z";
        assert_eq!(
            cells(C::Namespaces, json!({ "name": "ns", "pulp_created": created })),
            [("name", "ns".into()), ("created", "2026-11-29 10:00:00".into())]
        );
        let content = |kind, row| cells(C::Content { version: SYNC_V.into(), kind }, row);
        let digest = "sha256:0123456789abcdef0123456789abcdef";
        assert_eq!(
            content(
                ContentKind::Tag,
                json!({ "name": "1", "tagged_manifest": "/pulp/api/v3/content/container/manifests/0190ffff-9/", "pulp_created": created })
            ),
            [("name", "1".into()), ("manifest", "0190ffff-9".into()), ("created", "2026-11-29 10:00:00".into())]
        );
        assert_eq!(
            content(
                ContentKind::Manifest,
                json!({ "digest": digest, "media_type": "application/vnd.oci.image.manifest.v1+json", "architecture": "amd64" })
            ),
            [
                ("digest", "sha256:0123456789ab".into()),
                ("media_type", "application/vnd.oci.image.manifest.v1+json".into()),
                ("architecture", "amd64".into())
            ]
        );
        assert_eq!(
            content(ContentKind::Blob, json!({ "digest": digest, "pulp_created": created })),
            [("digest", digest.into()), ("created", "2026-11-29 10:00:00".into())]
        );
        assert_eq!(
            content(ContentKind::Signature, json!({ "name": "sha256:01@sig", "key_id": "ABCD", "type": "atomic" })),
            [("name", "sha256:01@sig".into()), ("key_id", "ABCD".into()), ("type", "atomic".into())]
        );
    }

    #[test]
    fn container_version_rows_offer_content_compare_repair_delete_only() {
        let row = json!({ "pulp_href": "/pulp/api/v3/repositories/container/container/1/versions/2/" });
        assert_eq!(
            Kind::Versions(None).item_actions(&row),
            [Act::Content, Act::Compare, Act::Repair, Act::Delete, Act::PruneOrphans, Act::Inspect]
        );
        assert!(Kind::Versions(None).item_actions(&json!({ "pulp_href": "/x/rpm/rpm/1/versions/1/" })).contains(&Act::Publish));
    }

    /// Pulp's access policy of push repository versions allows only list and retrieve: no Repair, no Delete.
    #[test]
    fn a_push_repository_version_offers_no_repair_and_no_delete() {
        let acts = |href: &str| Kind::Versions(None).item_actions(&json!({ "pulp_href": href }));
        assert_eq!(acts(PUSH_V), [Act::Content, Act::Compare, Act::PruneOrphans, Act::Inspect]);
        assert!(acts(SYNC_V).contains(&Act::Repair) && acts(SYNC_V).contains(&Act::Delete), "{:?}", acts(SYNC_V));
    }

    #[test]
    fn container_action_keys_are_unique_and_avoid_list_keys() {
        let reserved = "jkgGhnprsSt q?:N/";
        for c in screens() {
            let acts = Kind::Container(c.clone()).item_actions(&json!({}));
            let keys: Vec<char> = acts.iter().map(|a| a.key()).collect();
            let mut dedup = keys.clone();
            dedup.sort();
            dedup.dedup();
            assert_eq!(keys.len(), dedup.len(), "duplicate action key in {c:?}: {keys:?}");
            assert!(keys.iter().all(|k| !reserved.contains(*k)), "{c:?} uses a reserved key: {keys:?}");
            assert!(!c.columns().is_empty(), "{c:?}");
            if let Some(at) = acts.iter().position(|a| *a == Act::ObjectRoles) {
                assert_eq!(acts.get(at + 1), Some(&Act::Inspect), "{c:?}: ObjectRoles just before Inspect");
            }
        }
        use ContainerScreen as C;
        assert_eq!(
            C::Repos(RepoKind::Push).actions(),
            [Act::Versions, Act::Content, Act::Sign, Act::RemoveSignatures, Act::Edit, Act::ObjectRoles, Act::Inspect]
        );
        assert_eq!(C::Namespaces.actions(), [Act::Create, Act::Delete, Act::ObjectRoles, Act::Inspect]);
        assert_eq!(C::Content { version: PUSH_V.into(), kind: ContentKind::Blob }.actions(), [Act::Inspect, Act::Labels]);
    }

    #[test]
    fn a_container_content_screen_names_an_object() {
        assert!(Kind::Container(ContainerScreen::Content { version: SYNC_V.into(), kind: ContentKind::Tag }).names_an_object());
        assert!(!Kind::Container(ContainerScreen::Repos(RepoKind::Sync)).names_an_object());
    }
}
