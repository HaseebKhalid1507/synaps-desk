use super::*;

/// The subset of classic BPF the program uses, run on a `seccomp_data`.
fn run(p: &[libc::sock_filter], arch: u32, nr: u32, arg0: u64) -> u32 {
    let mut data = [0u8; 64];
    data[0..4].copy_from_slice(&nr.to_le_bytes());
    data[4..8].copy_from_slice(&arch.to_le_bytes());
    data[16..24].copy_from_slice(&arg0.to_le_bytes());
    let (mut pc, mut a) = (0usize, 0u32);
    for _ in 0..p.len() {
        let i = &p[pc];
        pc += 1;
        match i.code {
            LD_W_ABS => {
                let k = i.k as usize;
                a = u32::from_le_bytes(data[k..k + 4].try_into().unwrap());
            }
            JEQ_K => pc += if a == i.k { i.jt } else { i.jf } as usize,
            JGE_K => pc += if a >= i.k { i.jt } else { i.jf } as usize,
            RET_K => return i.k,
            c => panic!("opcode {c:#x}"),
        }
        assert!(pc < p.len(), "jumped out of the program");
    }
    panic!("ran off the end");
}

#[cfg(target_arch = "x86_64")]
#[test]
fn policy_v1_does_what_section_5_1_says() {
    let pid = 4242;
    let p = program(pid);
    assert_eq!(p.len(), 6 + SELF_ONLY.len() + DENIED.len() + 1 + 6);
    // Allowed: what the helper needs (read, write, mmap, exit_group, …).
    for nr in [0, 1, 3, 9, 10, 11, 12, 13, 14, 202, 228, 231, 318] {
        assert_eq!(run(&p, ARCH, nr, 0), RET_ALLOW, "nr {nr}");
    }
    for nr in DENIED {
        assert_eq!(run(&p, ARCH, nr, pid as u64), RET_EPERM, "nr {nr}");
    }
    for nr in SELF_ONLY {
        assert_eq!(run(&p, ARCH, nr, pid as u64), RET_ALLOW, "{nr} on itself");
        assert_eq!(run(&p, ARCH, nr, pid as u64 + 1), RET_EPERM, "{nr} on another pid");
        assert_eq!(run(&p, ARCH, nr, 0), RET_EPERM, "{nr} on its group");
        assert_eq!(run(&p, ARCH, nr, (-(pid as i64)) as u64), RET_EPERM, "{nr} on a group by number");
        assert_eq!(run(&p, ARCH, nr, u64::MAX), RET_EPERM, "{nr} on everything");
        assert_eq!(run(&p, ARCH, nr, (1 << 32) | pid as u64), RET_EPERM, "{nr}: the high word too");
    }
    assert_eq!(run(&p, 0x4000_00B7, 0, 0), RET_KILL_PROCESS, "aarch64 numbers");
    assert_eq!(run(&p, 0x4000_0003, 0, 0), RET_KILL_PROCESS, "i386 numbers");
    assert_eq!(run(&p, ARCH, 0x4000_0000, 0), RET_KILL_PROCESS, "x32");
    assert_eq!(run(&p, ARCH, 0x4000_0000 + 57, 0), RET_KILL_PROCESS, "x32 fork");
    assert_eq!(run(&p, ARCH, 0x3fff_ffff, 0), RET_ALLOW, "below x32");
}

#[cfg(target_arch = "x86_64")]
#[test]
fn the_hash_binds_the_program_to_its_pid() {
    assert_eq!(program_hash(1), program_hash(1));
    assert_ne!(program_hash(1), program_hash(2));
    assert_ne!(program_hash(1), 0);
    let p = program(77);
    let bytes: Vec<u8> = p.iter().flat_map(|i| [i.code.to_le_bytes().as_slice(), &[i.jt, i.jf], &i.k.to_le_bytes()].concat()).collect();
    assert_eq!(bytes.len(), 8 * p.len());
    assert_eq!(program_hash(77), fnv1a64(&bytes));
}

#[test]
fn the_numbers_are_x86_64_s() {
    // Spot checks against the kernel's table (arch/x86/entry/syscalls/syscall_64.tbl).
    #[cfg(target_arch = "x86_64")]
    {
        assert_eq!((libc::SYS_socket, libc::SYS_fork, libc::SYS_clone3, libc::SYS_execveat), (41, 57, 435, 322));
        for (nr, sys) in [
            (41, libc::SYS_socket),
            (53, libc::SYS_socketpair),
            (56, libc::SYS_clone),
            (57, libc::SYS_fork),
            (58, libc::SYS_vfork),
            (59, libc::SYS_execve),
            (76, libc::SYS_truncate),
            (101, libc::SYS_ptrace),
            (129, libc::SYS_rt_sigqueueinfo),
            (272, libc::SYS_unshare),
            (297, libc::SYS_rt_tgsigqueueinfo),
            (298, libc::SYS_perf_event_open),
            (308, libc::SYS_setns),
            (310, libc::SYS_process_vm_readv),
            (311, libc::SYS_process_vm_writev),
            (321, libc::SYS_bpf),
            (322, libc::SYS_execveat),
            (323, libc::SYS_userfaultfd),
            (424, libc::SYS_pidfd_send_signal),
            (425, libc::SYS_io_uring_setup),
            (426, libc::SYS_io_uring_enter),
            (427, libc::SYS_io_uring_register),
            (435, libc::SYS_clone3),
        ] {
            assert_eq!(nr, sys as u32);
            assert!(DENIED.contains(&nr));
        }
        assert_eq!(SELF_ONLY, [libc::SYS_kill as u32, libc::SYS_tkill as u32, libc::SYS_tgkill as u32]);
    }
}

/// What the lockdown leaves a process (§5.1's table, P3a's rows), probed
/// in a child that runs the same functions the helper does.
#[test]
fn a_locked_down_process_cannot_create_processes_or_reach_out() {
    let out = crate::pdf_test_roles::run_role("probe:full", &[]);
    let got: Vec<&str> = out.lines().collect();
    for want in [
        "setup nproc=1 seccomp=1",
        "socket_inet EPERM",
        "socket_unix EPERM",
        "socketpair EPERM",
        "fork EPERM",
        "clone3 EPERM",
        "execve EPERM",
        "truncate EPERM",
        "kill_parent EPERM",
        "kill_group EPERM",
        "kill_self ok",
        "ptrace EPERM",
        "io_uring EPERM",
        "unshare EPERM",
        "read_file ok",
    ] {
        assert!(got.contains(&want), "missing {want:?} in {got:?}");
    }
}

/// `RLIMIT_NPROC` 0 alone already stops fork; seccomp is the second lock.
#[test]
fn nproc_zero_alone_stops_fork() {
    let out = crate::pdf_test_roles::run_role("probe:nproc", &[]);
    assert!(out.lines().any(|l| l == "fork EAGAIN"), "{out}");
    assert!(out.lines().any(|l| l == "socket_inet ok"), "nproc doesn't touch the network: {out}");
}
