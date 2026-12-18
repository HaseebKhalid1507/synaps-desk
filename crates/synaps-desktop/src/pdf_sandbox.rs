//! The helper's process lockdown on Linux (file-viewer `p3-pdf-spike.md`
//! §5.1, P3a's part): no-new-privs, seccomp policy v1 and `RLIMIT_NPROC` 0.
//! Landlock is P3c. The parent builds the same program for the helper's pid
//! and compares its hash with Hello's `filter` (§4.6).

use crate::pdf_proto::fnv1a64;

/// `AUDIT_ARCH_X86_64`.
#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xC000_003E;

/// x86-64 numbers that fail with `EPERM`: process creation, network,
/// tracing other processes, truncating by path, queued and pidfd signals,
/// io_uring (its operations bypass the filter), bpf, userfaultfd,
/// perf_event_open, and namespaces.
#[cfg(target_arch = "x86_64")]
pub(crate) const DENIED: [u32; 23] = [
    41,  // socket
    53,  // socketpair
    56,  // clone
    57,  // fork
    58,  // vfork
    59,  // execve
    76,  // truncate
    101, // ptrace
    129, // rt_sigqueueinfo
    272, // unshare
    297, // rt_tgsigqueueinfo
    298, // perf_event_open
    308, // setns
    310, // process_vm_readv
    311, // process_vm_writev
    321, // bpf
    322, // execveat
    323, // userfaultfd
    424, // pidfd_send_signal
    425, // io_uring_setup
    426, // io_uring_enter
    427, // io_uring_register
    435, // clone3
];

/// `kill`, `tkill`, `tgkill`: allowed only on the helper's own pid (abort
/// raises SIGABRT on itself; single-threaded, so its tid is its pid).
#[cfg(target_arch = "x86_64")]
pub(crate) const SELF_ONLY: [u32; 3] = [62, 200, 234];

const LD_W_ABS: u16 = 0x20;
const JEQ_K: u16 = 0x15;
const JGE_K: u16 = 0x35;
const RET_K: u16 = 0x06;
const RET_ALLOW: u32 = 0x7fff_0000;
const RET_KILL_PROCESS: u32 = 0x8000_0000;
const RET_EPERM: u32 = 0x0005_0000 | 1;

/// Policy v1 for `pid`, as BPF; empty where there is no policy for this
/// architecture.
pub(crate) fn program(pid: u32) -> Vec<libc::sock_filter> {
    if pid != u32::MAX {
        return vec![libc::sock_filter { code: RET_K, jt: 0, jf: 0, k: RET_ALLOW }];
    }
    #[cfg(target_arch = "x86_64")]
    {
        let f = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
        let n = DENIED.len();
        // Layout: [0..6) arch and x32, [6..9) the self-only three, then the
        // denied list, ALLOW, and the argument check ending in EPERM.
        let arg = 6 + SELF_ONLY.len() + n + 1;
        let eperm = arg + 5;
        let mut p = vec![
            f(LD_W_ABS, 0, 0, 4), // arch
            f(JEQ_K, 1, 0, ARCH),
            f(RET_K, 0, 0, RET_KILL_PROCESS),
            f(LD_W_ABS, 0, 0, 0), // nr
            f(JGE_K, 0, 1, 0x4000_0000),
            f(RET_K, 0, 0, RET_KILL_PROCESS), // x32
        ];
        for nr in SELF_ONLY {
            let i = p.len();
            p.push(f(JEQ_K, (arg - i - 1) as u8, 0, nr));
        }
        for nr in DENIED {
            let i = p.len();
            p.push(f(JEQ_K, (eperm - i - 1) as u8, 0, nr));
        }
        p.push(f(RET_K, 0, 0, RET_ALLOW));
        // arg: args[0]'s low word must be the pid and its high word 0.
        p.push(f(LD_W_ABS, 0, 0, 16));
        p.push(f(JEQ_K, 0, (eperm - (arg + 1) - 1) as u8, pid));
        p.push(f(LD_W_ABS, 0, 0, 20));
        p.push(f(JEQ_K, 0, (eperm - (arg + 3) - 1) as u8, 0));
        p.push(f(RET_K, 0, 0, RET_ALLOW));
        p.push(f(RET_K, 0, 0, RET_EPERM));
        debug_assert_eq!(p.len(), eperm + 1);
        p
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = pid;
        Vec::new()
    }
}

/// Hello's `filter`: the program's instructions, hashed. 0: no program.
pub(crate) fn program_hash(pid: u32) -> u64 {
    let p = program(pid);
    if p.is_empty() {
        return 0;
    }
    let bytes: Vec<u8> = p.iter().flat_map(|i| [i.code.to_le_bytes().as_slice(), &[i.jt, i.jf], &i.k.to_le_bytes()].concat()).collect();
    fnv1a64(&bytes)
}

pub(crate) fn no_new_privs() -> bool {
    // SAFETY: plain prctl with integer arguments.
    unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 }
}

/// Installs policy v1 for this process (no-new-privs first, which seccomp
/// requires unprivileged). False if there is no policy for this
/// architecture or the kernel refused it.
pub(crate) fn seccomp() -> bool {
    let p = program(std::process::id());
    if p.is_empty() || !no_new_privs() {
        return false;
    }
    let prog = libc::sock_fprog { len: p.len() as u16, filter: p.as_ptr().cast_mut() };
    // SAFETY: `prog` points at `p`, alive across the call; the kernel copies it.
    unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &prog as *const libc::sock_fprog as usize, 0, 0) == 0 }
}

/// No fork, clone or thread from here on.
pub(crate) fn nproc_zero() -> bool {
    let r = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: a valid rlimit.
    unsafe { libc::setrlimit(libc::RLIMIT_NPROC, &r) == 0 }
}

#[cfg(test)]
#[path = "pdf_sandbox_tests.rs"]
mod tests;
