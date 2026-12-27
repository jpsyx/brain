use super::decision::{GroupEvidence, Observed};
use super::process::{ProcessProbe as _, SystemProbe, boot_id};
use super::test_agent::Agent;

#[test]
fn a_start_time_is_stable_and_belongs_to_one_process() {
    let me = std::process::id();
    let first = SystemProbe.started(me);
    assert!(matches!(&first, Observed::Started(text) if !text.is_empty()));
    assert_eq!(first, SystemProbe.started(me));
}

#[test]
fn a_group_is_seen_and_gone() {
    let mut agent = Agent::start("exec sleep 600");
    let pid = agent.pid();
    let leader = SystemProbe.started(pid);
    assert_eq!(SystemProbe.group(pid), GroupEvidence::Present { leader });
    assert_eq!(SystemProbe.members(pid).unwrap().len(), 1);
    agent.end();
    assert_eq!(SystemProbe.group(pid), GroupEvidence::Empty);
    assert_eq!(SystemProbe.started(pid), Observed::Missing);
    assert_eq!(SystemProbe.members(pid), Some(Vec::new()));
}

#[test]
fn a_group_without_its_leader_is_still_there() {
    let mut agent = Agent::start("sleep 600 >/dev/null & echo ready");
    agent.wait_until_ready();
    agent.0.wait().unwrap();
    let left = GroupEvidence::Present {
        leader: Observed::Missing,
    };
    assert_eq!(SystemProbe.group(agent.pid()), left);
}

#[test]
fn an_id_no_agent_can_have_is_unreadable() {
    let own_group = u32::try_from(nix::unistd::getpgrp().as_raw()).unwrap();
    for pid in [0, 1, own_group, u32::MAX] {
        assert_eq!(SystemProbe.group(pid), GroupEvidence::Unreadable);
    }
}

#[test]
fn a_boot_id_is_stable_and_safe_in_a_file_name() {
    let id = boot_id().unwrap();
    assert_eq!(id, boot_id().unwrap());
    assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
}
