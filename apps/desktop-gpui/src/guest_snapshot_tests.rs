use super::{
    inventory,
    tests::{queries, sample, simulate, simulate_with_form},
    *,
};
use serde_json::json;
use std::sync::Arc;

const DIGEST: &str = "0123456789012345678901234567890123456789";

fn permissions() -> Value {
    json!({"/vms":{"VM.Audit":1, "VM.Snapshot":1}})
}

fn replies(kind: &str) -> Vec<(String, Value)> {
    let mut sequence = queries(sample(kind, "running"), permissions());
    let config = if kind == "lxc" {
        json!({"digest":DIGEST,"onboot":1,"startup":"order=3,up=15",
            "rootfs":"pool:subvol-202-disk-0,size=8G","mp0":"/private-path,mp=/media,ro=1",
            "net0":"name=eth0,bridge=vmbr0,tag=22,ip=dhcp","sshkeys":"private-value"})
    } else {
        json!({"digest":DIGEST,"scsi0":"pool:vm-202-disk-0,size=32G,serial=private-value",
            "net0":"virtio=00:00:00:00:00:00,bridge=vmbr0","ipconfig0":"ip=192.0.2.23/24","cipassword":"private-value"})
    };
    sequence.push((
        format!("GET /api2/json/nodes/pve/{kind}/202/config?current=1"),
        config,
    ));
    sequence.push((
        format!("GET /api2/json/nodes/pve/{kind}/202/snapshot"),
        json!([
            {"name":"older","snaptime":1,"description":"first"},
            {"name":"current","digest":DIGEST,"parent":"recent","running":1},
            {"name":"recent","snaptime":2,"parent":"older","vmstate":1}
        ]),
    ));
    sequence
}

fn load(kind: &str) -> (Item, snapshots::Details) {
    let item = inventory(json!([sample(kind, "running")]), &permissions())
        .unwrap()
        .remove(0);
    let (client, worker) = simulate(replies(kind));
    let details = client.guest_details(&item.guest).unwrap();
    worker.join().unwrap();
    (item, details)
}

#[test]
fn hardware_contains_only_display_fields_and_current_is_not_a_snapshot() {
    for kind in ["qemu", "lxc"] {
        let (_, details) = load(kind);
        let cfg = details.config.unwrap();
        assert_eq!(cfg.networks.len(), 1);
        assert!(cfg.networks[0].1.contains("vmbr0"));
        assert!(cfg.disks.iter().all(|(_, v)| !v.contains("private")));
        if kind == "qemu" {
            assert_eq!(cfg.disks[0].1, "pool  ·  32G");
            assert!(cfg.networks[0].1.contains("192.0.2.23/24"));
        } else {
            assert_eq!(cfg.disks.len(), 2);
            assert!(cfg.disks.iter().any(|(_, v)| v.contains("/media")));
            assert!(cfg.networks[0].1.contains("VLAN 22"));
            assert!(cfg.startup.contains("순서 3"));
        }
        let tree = details.snapshots.unwrap();
        assert_eq!(tree.points.len(), 2);
        assert_eq!(tree.points[0].name, "recent");
        assert_eq!(tree.parent.as_deref(), Some("recent"));
        assert_eq!(tree.points[0].parent.as_deref(), Some("older"));
    }
}

#[test]
fn snapshot_validation_denies_reserved_names_duplicates_and_inconsistent_state() {
    let (mut item, details) = load("qemu");
    for name in [
        "",
        "a",
        "1data",
        "CURRENT",
        "vzdump",
        "pending",
        "old.1",
        "recent",
        "x/y",
        "test?",
        "a;b",
        &"x".repeat(41),
    ] {
        assert!(details.prepare(&item, name, "").is_err(), "{name}");
    }
    assert!(details.prepare(&item, "test-A_2", "ok").is_ok());
    assert!(details.prepare(&item, "test", "x\ny").is_err());
    assert!(details.prepare(&item, "test", &"열".repeat(201)).is_err());
    item.guest.status = "stopped".into();
    assert!(details.prepare(&item, "test", "").is_err());
    let grant = json!({"/vms":{"VM.Snapshot":1},"/vms/202":{"VM.PowerMgmt":1}});
    let item = inventory(json!([sample("lxc", "running")]), &grant)
        .unwrap()
        .remove(0);
    assert!(!item.snapshot_allowed());
}

#[test]
fn a_revised_snapshot_must_pass_validation_with_its_new_fields() {
    for kind in ["qemu", "lxc"] {
        let (mut item, details) = load(kind);
        let initial = details.prepare(&item, "save-1", "업데이트 전").unwrap();
        assert!(
            details
                .prepare(&item, "recent", &initial.description)
                .is_err()
        );
        let revised = details.prepare(&item, " save-2 ", " 수정된 설명 ").unwrap();
        assert_eq!(revised.name, "save-2");
        assert_eq!(revised.description, "수정된 설명");

        item.snapshot = false;
        assert!(
            details
                .prepare(&item, &revised.name, &revised.description)
                .is_err()
        );
    }
}

#[test]
fn sends_snapshot_form_once_and_polls_only_matching_task() {
    let owner = Arc::new(());
    for (kind, job, exit) in [
        ("qemu", "qmsnapshot", "OK"),
        ("lxc", "vzsnapshot", "OK"),
        ("lxc", "vzsnapshot", "failed"),
        ("qemu", "wrong", "OK"),
    ] {
        let (item, details) = load(kind);
        let request = details.prepare(&item, "before_v2", "a&b").unwrap();
        let mut sequence = replies(kind);
        let id = format!("UPID:pve:0001:0002:0003:{job}:202:person@pve:");
        sequence.push((
            format!("POST /api2/json/nodes/pve/{kind}/202/snapshot"),
            json!(id),
        ));
        if job != "wrong" {
            sequence.push((
                format!(
                    "GET /api2/json/nodes/pve/tasks/{}/status",
                    id.replace(':', "%3A").replace('@', "%40")
                ),
                json!({"status":"stopped","exitstatus":exit}),
            ));
        }
        let (client, worker) =
            simulate_with_form(sequence, Some("snapname=before_v2&description=a%26b"));
        let result = client.snapshot(&item.guest, &request, &Arc::downgrade(&owner));
        worker.join().unwrap();
        assert_eq!(result.is_ok(), exit == "OK" && job != "wrong", "{result:?}");
    }
}

#[test]
fn changing_selection_identity_revision_or_grants_prevents_submission() {
    let (item, details) = load("lxc");
    let create = details.prepare(&item, "save1", "").unwrap();
    for change in [
        "dropped",
        "name",
        "permission",
        "lock",
        "revision",
        "inconsistent",
        "duplicate",
        "missing",
    ] {
        let mut sequence = replies("lxc");
        let owner = Arc::new(());
        let lease = Arc::downgrade(&owner);
        match change {
            "dropped" => drop(owner),
            "name" => {
                sequence[0].1[0]["name"] = json!("recycled");
                sequence.truncate(2);
            }
            "permission" => {
                sequence[1].1 = json!({});
                sequence.truncate(2);
            }
            "lock" => {
                sequence[0].1[0]["lock"] = json!("backup");
                sequence.truncate(2);
            }
            "revision" => {
                sequence[2].1["digest"] = json!("a".repeat(40));
                sequence[3].1[1]["digest"] = json!("a".repeat(40));
            }
            "inconsistent" => sequence[3].1[1]["digest"] = json!("a".repeat(40)),
            "duplicate" => sequence[3].1[0]["name"] = json!("save1"),
            _ => sequence[3].1 = json!([]),
        }
        let (client, worker) = simulate(sequence);
        let result = client.snapshot(&item.guest, &create, &lease);
        worker.join().unwrap();
        let message = result.unwrap_err();
        assert!(
            message.contains("변경")
                || message.contains("구성")
                || message.contains("이미")
                || message.contains("응답 형식"),
            "{change}: {message}"
        );
    }
}
