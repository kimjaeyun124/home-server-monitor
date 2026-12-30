//! 실행 현황은 Compose 컨테이너와 Swarm 서비스, 개별 컨테이너를 한 항목씩 센다.
use super::{Catalog, Container};
use crate::ssh::inventory::Service;
use std::collections::BTreeMap;

pub(super) const PAGE: usize = 16;

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Scope {
    #[default]
    All,
    Compose,
    Swarm,
    Local,
}

pub(super) enum Origin {
    Container { project: Option<String>, id: String },
    Service(String),
}

#[derive(Default)]
pub(super) struct Filter {
    pub scope: Scope,
    pub group: Option<String>,
    pub attention: bool,
    pub page: usize,
}

#[derive(Default)]
pub(super) struct Results<'a> {
    pub compose: BTreeMap<&'a str, Vec<&'a Container>>,
    pub services: Vec<(usize, &'a Service)>,
    pub local: Vec<&'a Container>,
    pub count: usize,
    pub attention: usize,
    pub origin_page: Option<usize>,
}

// 작업 완료율을 표시하는 문자열, 판독 불가능한 수치와 의도한 0/0은 제외한다.
pub(super) fn shortfall(replicas: &str) -> bool {
    let Some((live, goal)) = replicas.split_once('/') else {
        return false;
    };
    matches!((live.trim().parse::<u32>(), goal.trim().parse::<u32>()),
        (Ok(live), Ok(goal)) if live < goal)
}

fn inactive(c: &Container) -> bool {
    matches!(
        c.state.as_str(),
        "exited" | "paused" | "created" | "dead" | "stopped" | "restarting" | "removing"
    )
}

impl Filter {
    pub(super) fn for_project(name: &str) -> Self {
        // 직접 배포에서 쓰는 Compose -p 값이다. 소유권 또는 버전 판정에는 사용하지 않는다.
        Self {
            scope: Scope::Compose,
            group: Some(format!("hsp-{name}")),
            ..Default::default()
        }
    }

    pub(super) fn clear_project_attention(&mut self) -> bool {
        if self.group.is_none() || !self.attention {
            return false;
        }
        self.attention = false;
        true
    }

    pub(super) fn select<'a>(&self, c: &'a Catalog, query: &str) -> Results<'a> {
        self.select_with_origin(c, query, None)
    }

    pub(super) fn select_with_origin<'a>(
        &self,
        c: &'a Catalog,
        query: &str,
        origin: Option<&Origin>,
    ) -> Results<'a> {
        let mut result = Results::default();
        let query = query.trim().to_lowercase();
        let matches = |group: &str, name: &str, image: &str, id: &str| {
            if query.is_empty() {
                return true;
            }
            let fields = format!("{group} {name} {image}").to_lowercase();
            query.split_whitespace().all(|word| {
                fields.contains(word)
                    || (word.len() >= 4
                        && id
                            .get(..word.len())
                            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(word)))
            })
        };
        let is_container = |group: Option<&str>, target: &str| {
            matches!(origin, Some(Origin::Container { project, id })
                if project.as_deref() == group && id == target)
        };
        let mut show = |attention: bool, is_origin: bool| {
            result.attention += usize::from(attention);
            if self.attention && !attention {
                return false;
            }
            let page = result.count / PAGE;
            result.count += 1;
            if is_origin {
                result.origin_page = Some(page);
            }
            page == self.page
        };
        if matches!(self.scope, Scope::All | Scope::Compose) {
            for (name, items) in &c.compose {
                if self.group.as_ref().is_some_and(|group| name != group) {
                    continue;
                }
                for item in items {
                    if matches(name, &item.name, &item.image, &item.id)
                        && show(inactive(item), is_container(Some(name), &item.id))
                    {
                        result.compose.entry(name.as_str()).or_default().push(item);
                    }
                }
            }
        }
        if matches!(self.scope, Scope::All | Scope::Swarm) {
            for (index, item) in c.services.iter().enumerate() {
                if matches(&item.id, &item.name, &item.image, &item.id)
                    && show(
                        shortfall(&item.replicas),
                        matches!(origin, Some(Origin::Service(id)) if id == &item.id),
                    )
                {
                    result.services.push((index, item));
                }
            }
        }
        if matches!(self.scope, Scope::All | Scope::Local) {
            for item in &c.local {
                if matches("", &item.name, &item.image, &item.id)
                    && show(inactive(item), is_container(None, &item.id))
                {
                    result.local.push(item);
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(name: &str, state: &str) -> Container {
        Container {
            id: "f".repeat(64),
            name: name.into(),
            state: state.into(),
            image: "example/db:16".into(),
            created: String::new(),
        }
    }

    fn service(id: &str, replicas: &str) -> Service {
        Service {
            id: id.into(),
            replicas: replicas.into(),
            name: "preview-web".into(),
            image: "example/web".into(),
        }
    }

    #[test]
    fn container_queries_require_a_prefix_and_preserve_the_original_id() {
        let mut data = Catalog::default();
        let mut preview = container("web", "running");
        preview.id = "4bca1234".repeat(8);
        data.compose.insert("sample".into(), vec![preview]);
        data.local.push(container("web", "exited"));
        let f = Filter::default();
        let matched = f.select(&data, "4BCA web sample");
        assert_eq!(matched.count, 1);
        assert_eq!(matched.compose["sample"][0].id, "4bca1234".repeat(8));
        assert_eq!(f.select(&data, "4bc").count, 0);
        assert_eq!(f.select(&data, "1234").count, 0);
        assert_eq!(f.select(&data, &"f".repeat(64)).local.len(), 1);
        assert_eq!(f.select(&data, &"f".repeat(65)).count, 0);
    }

    #[test]
    fn shortages_require_explicit_comparable_replica_counts() {
        assert!(shortfall("0/3"));
        assert!(shortfall(" 1 / 2 "));
        for value in [
            "0/0",
            "1/1",
            "3/2",
            "-1/1",
            "?/2",
            "1/5 (2/5 completed)",
            "1/3/4",
            "1/99999999999999999999999",
        ] {
            assert!(!shortfall(value), "{value}");
        }
    }

    #[test]
    fn clearing_attention_within_one_project_preserves_the_exact_group() {
        let mut catalog = Catalog::default();
        catalog.compose.insert(
            "hsp-api".into(),
            vec![container("web", "running"), container("worker", "exited")],
        );
        catalog
            .compose
            .insert("hsp-api-dev".into(), vec![container("web", "exited")]);
        catalog.local.push(container("web", "running"));
        let mut f = Filter::for_project("api");
        f.attention = true;
        assert_eq!(f.select(&catalog, "").count, 1);
        assert!(f.clear_project_attention());
        assert_eq!(f.group.as_deref(), Some("hsp-api"));
        assert!(f.scope == Scope::Compose && !f.attention);
        assert_eq!(f.select(&catalog, "").count, 2);
        assert!(!f.clear_project_attention());
        for scope in [Scope::All, Scope::Compose, Scope::Swarm, Scope::Local] {
            let mut unscoped = Filter {
                scope,
                attention: true,
                ..Filter::default()
            };
            assert!(!unscoped.clear_project_attention());
            assert!(unscoped.attention && unscoped.scope == scope);
        }
    }

    #[test]
    fn deployment_group_does_not_admit_similar_names_or_unrelated_resources() {
        let mut c = Catalog::default();
        c.compose.insert(
            "hsp-app".into(),
            vec![
                container("app-web", "running"),
                container("app-db", "exited"),
            ],
        );
        c.compose
            .insert("hsp-app-dev".into(), vec![container("app-web", "exited")]);
        c.compose
            .insert("app".into(), vec![container("hsp-app", "exited")]);
        c.local.push(container("hsp-app", "exited"));
        c.services.push(service("hsp-app", "0/2"));
        let mut f = Filter::for_project("app");
        let rows = f.select(&c, "");
        assert_eq!((rows.count, rows.attention), (2, 1));
        assert!(rows.local.is_empty() && rows.services.is_empty());
        assert_eq!(f.select(&c, "web").count, 1);
        f.attention = true;
        assert_eq!(f.select(&c, "").compose["hsp-app"][0].name, "app-db");
        c.compose.remove("hsp-app");
        assert_eq!(f.select(&c, "").count, 0);
        assert_eq!(Filter::default().select(&c, "").count, 4);
    }

    #[test]
    fn deployment_group_paginates_only_its_members() {
        let mut c = Catalog::default();
        c.compose
            .insert("hsp-a".into(), vec![container("first", "running")]);
        c.compose.insert(
            "hsp-b".into(),
            (0..PAGE + 1)
                .map(|i| container(&i.to_string(), "running"))
                .collect(),
        );
        let mut f = Filter::for_project("b");
        assert_eq!(f.select(&c, "").compose["hsp-b"].len(), PAGE);
        f.page = 1;
        let page = f.select(&c, "");
        assert_eq!(page.count, PAGE + 1);
        assert_eq!(page.compose["hsp-b"].len(), 1);
        assert_eq!(page.compose["hsp-b"][0].name, PAGE.to_string());
    }

    #[test]
    fn compose_search_returns_only_matching_rows_and_counts_after_scope_and_query() {
        let mut data = Catalog::default();
        data.compose.insert(
            "preview".into(),
            vec![container("one", "running"), container("two", "restarting")],
        );
        data.local.push(container("preview-db", "exited"));
        data.services.push(service("known", "0/1"));
        let mut f = Filter {
            scope: Scope::Compose,
            ..Default::default()
        };
        let rows = f.select(&data, " Preview DB two ");
        assert_eq!((rows.count, rows.attention), (1, 1));
        assert_eq!(rows.compose["preview"][0].name, "two");
        f.attention = true;
        assert_eq!(f.select(&data, "").count, 1);
        f.scope = Scope::All;
        assert_eq!(f.select(&data, "preview").count, 3);
        assert_eq!(f.select(&data, "known").services[0].1.id, "known");
    }

    #[test]
    fn a_page_can_end_mid_group_without_hiding_or_duplicating_subsequent_services() {
        let mut data = Catalog::default();
        data.compose.insert(
            "app".into(),
            (0..=PAGE)
                .map(|i| container(&format!("c{i}"), "running"))
                .collect(),
        );
        data.services = vec![service("alpha", "2/2"), service("beta", "1/2")];
        data.local.push(container("last", "dead"));
        let mut f = Filter::default();
        let first = f.select(&data, "");
        assert_eq!((first.count, first.attention), (PAGE + 4, 2));
        assert_eq!(first.compose["app"].len(), PAGE);
        assert!(first.services.is_empty() && first.local.is_empty());
        f.page = 1;
        let rest = f.select(&data, "");
        assert_eq!(rest.compose["app"][0].name, format!("c{PAGE}"));
        assert_eq!(rest.services[1].1.id, "beta");
        assert_eq!(rest.local[0].name, "last");
        f.page = 0;
        f.attention = true;
        let attention = f.select(&data, "");
        assert_eq!(attention.services[0].0, 1);
        assert_eq!(attention.services[0].1.id, "beta");
    }
}
