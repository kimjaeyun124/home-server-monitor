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

#[derive(Default)]
pub(super) struct Filter {
    pub scope: Scope,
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
    pub(super) fn select<'a>(&self, c: &'a Catalog, query: &str) -> Results<'a> {
        let mut result = Results::default();
        let query = query.trim().to_lowercase();
        let matches = |group: &str, name: &str, image: &str| {
            if query.is_empty() {
                return true;
            }
            let fields = format!("{group} {name} {image}").to_lowercase();
            query.split_whitespace().all(|word| fields.contains(word))
        };
        let mut show = |attention: bool| {
            result.attention += usize::from(attention);
            if self.attention && !attention {
                return false;
            }
            let index = result.count;
            result.count += 1;
            index / PAGE == self.page
        };
        if matches!(self.scope, Scope::All | Scope::Compose) {
            for (name, items) in &c.compose {
                for item in items {
                    if matches(name, &item.name, &item.image) && show(inactive(item)) {
                        result.compose.entry(name.as_str()).or_default().push(item);
                    }
                }
            }
        }
        if matches!(self.scope, Scope::All | Scope::Swarm) {
            for (index, item) in c.services.iter().enumerate() {
                if matches(&item.id, &item.name, &item.image) && show(shortfall(&item.replicas)) {
                    result.services.push((index, item));
                }
            }
        }
        if matches!(self.scope, Scope::All | Scope::Local) {
            for item in &c.local {
                if matches("", &item.name, &item.image) && show(inactive(item)) {
                    result.local.push(item);
                }
            }
        }
        result
    }
}
