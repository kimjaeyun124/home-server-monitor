//! 게스트별 설정 상한의 합계를 본체와 비교한다. 실측 부하나 추가 생성 가능량을 추정하지 않는다.
use super::*;

#[derive(Default)]
struct Resource {
    total: u128,
    unknown: usize,
}

impl Resource {
    fn add(&mut self, value: Option<u64>) {
        if let Some(n) = value.filter(|n| *n > 0) {
            self.total += u128::from(n);
        } else {
            self.unknown += 1;
        }
    }

    fn describe(&self, physical: u64, format: fn(u64) -> String) -> (String, String) {
        let Ok(n) = u64::try_from(self.total) else {
            return ("—".into(), "합계 범위 초과".into());
        };
        // 일부 항목만 알 때 전체 비율을 표시하면 여유 공간으로 오해할 수 있다.
        if self.unknown != 0 {
            let known = if n == 0 {
                "—".into()
            } else {
                format!("{} 이상", format(n))
            };
            return (known, format!("{}대 미확인", self.unknown));
        }
        let ratio = match physical {
            0 => "본체 정보 없음".into(),
            _ if n == 0 => "할당 없음".into(),
            _ => {
                let x = n as f64 / physical as f64;
                if x < 0.01 {
                    "본체의 0.01배 미만".into()
                } else {
                    format!("본체의 {x:.2}배")
                }
            }
        };
        (format(n), ratio)
    }
}

#[derive(Default)]
struct Group {
    vms: usize,
    containers: usize,
    cpu: Resource,
    ram: Resource,
}

impl Group {
    fn add(&mut self, item: &Item) {
        match item.guest.kind.as_str() {
            "qemu" => self.vms += 1,
            "lxc" => self.containers += 1,
            _ => return,
        }
        self.cpu.add(item.maxcpu.map(u64::from));
        self.ram.add(item.maxmem);
    }

    fn row(&self, title: &str, host: &Snapshot) -> Div {
        let (cpu, cpu_ratio) = self.cpu.describe(host.cores.into(), |n| format!("{n}개"));
        let (ram, ram_ratio) = self.ram.describe(host.ram, memory);
        row()
            .gap(px(12.))
            .child(
                col()
                    .w(px(144.))
                    .gap(px(2.))
                    .child(bold(
                        format!("{title}  {}대", self.vms + self.containers),
                        13.,
                    ))
                    .child(label(
                        format!("VM {}  ·  LXC {}", self.vms, self.containers),
                        12.,
                        MUTED,
                    )),
            )
            .child(cell(cpu, cpu_ratio))
            .child(cell(ram, ram_ratio))
    }
}

fn cell(amount: String, hint: String) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(bold(amount, 14.))
        .child(label(hint, 12., MUTED))
}

fn groups(items: &[Item], node: &str) -> (Group, Group) {
    let (mut running, mut total) = (Group::default(), Group::default());
    for item in items.iter().filter(|i| i.guest.node == node) {
        total.add(item);
        if item.guest.status == "running" {
            running.add(item);
        }
    }
    (running, total)
}

pub(super) fn view(items: &[Item], host: &Snapshot) -> Div {
    let (running, total) = groups(items, &host.node);
    let panel = col()
        .bg(rgb(0xf5f8fd))
        .rounded(px(9.))
        .p(px(13.))
        .gap(px(9.))
        .flex_shrink_0();
    if total.vms + total.containers == 0 {
        return panel.child(label(
            "이 노드에서 할당량을 비교할 게스트가 없습니다.",
            13.,
            MUTED,
        ));
    }
    panel
        .child(
            row()
                .gap(px(12.))
                .child(label("게스트 할당량", 12., MUTED).w(px(144.)))
                .child(
                    label(
                        format!("가상 CPU  ·  본체 논리 코어 {}개", host.cores),
                        12.,
                        MUTED,
                    )
                    .flex_1(),
                )
                .child(label(format!("메모리  ·  본체 {}", memory(host.ram)), 12., MUTED).flex_1()),
        )
        .child(running.row("실행 중", host))
        .child(div().h(px(1.)).bg(rgb(LINE)))
        .child(total.row("전체", host))
        .child(label(
            "이 노드에서 조회되는 게스트의 설정 상한 합계입니다. 실제 사용량은 달라질 수 있습니다.",
            12.,
            MUTED,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_only_visible_local_guests_and_keeps_stopped_limits_separate() {
        let items: Vec<Item> = serde_json::from_value(serde_json::json!([
            {"type":"qemu","vmid":102,"node":"lab","status":"running","maxcpu":4,"mem":77,"maxmem":200},
            {"type":"lxc","vmid":103,"node":"lab","status":"running","maxcpu":2,"mem":55,"maxmem":300},
            {"type":"lxc","vmid":104,"node":"lab","status":"stopped","maxcpu":2,"maxmem":100},
            {"type":"qemu","vmid":105,"node":"other","status":"running","maxcpu":50,"maxmem":999},
            {"type":"storage","vmid":106,"node":"lab","status":"running","maxcpu":50,"maxmem":999}
        ])).unwrap();
        let (running, total) = groups(&items, "lab");
        assert_eq!(
            (
                running.vms,
                running.containers,
                running.cpu.total,
                running.ram.total
            ),
            (1, 1, 6, 500)
        );
        assert_eq!(
            (
                total.vms,
                total.containers,
                total.cpu.total,
                total.ram.total
            ),
            (1, 2, 8, 600)
        );
        assert_eq!(
            total.cpu.describe(4, |cpu| cpu.to_string()).1,
            "본체의 2.00배"
        );
        let (missing, empty) = groups(&items, "no-node");
        assert_eq!((missing.cpu.total, empty.ram.total), (0, 0));
    }

    #[test]
    fn reports_known_lower_bound_and_omits_partial_ratios() {
        let mut ram = Resource::default();
        ram.add(None);
        ram.add(Some(0));
        assert_eq!(
            ram.describe(1024, memory),
            ("—".into(), "2대 미확인".into())
        );
        ram.add(Some(2 << 30));
        assert_eq!(
            ram.describe(4 << 30, memory),
            ("2.0 GiB 이상".into(), "2대 미확인".into())
        );
        ram.add(Some(u64::MAX));
        assert_eq!(ram.describe(4 << 30, memory).1, "합계 범위 초과");
    }
}
