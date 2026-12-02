//! Generated from `syscall/sysnums.list`, `sysnums-arm64.h` and
//! `sysnums-arm.h`. Do not edit by hand: run `rust/tools/gen_sysnums.py`.

/// PRoot's neutral syscall identifiers (`Sysnum` in the C sources).
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(non_camel_case_types)]
pub enum Sysnum {
    Void = 0,
    ARM_BASE = 1,
    ARM_breakpoint = 2,
    ARM_cacheflush = 3,
    ARM_set_tls = 4,
    ARM_usr26 = 5,
    ARM_usr32 = 6,
    X32_SYSCALL_BIT = 7,
    _llseek = 8,
    _newselect = 9,
    _sysctl = 10,
    accept = 11,
    accept4 = 12,
    access = 13,
    acct = 14,
    add_key = 15,
    adjtimex = 16,
    afs_syscall = 17,
    alarm = 18,
    arch_prctl = 19,
    arch_specific_syscall = 20,
    arm_fadvise64_64 = 21,
    arm_sync_file_range = 22,
    bdflush = 23,
    bind = 24,
    bpf = 25,
    break_ = 26,
    brk = 27,
    cacheflush = 28,
    capget = 29,
    capset = 30,
    chdir = 31,
    chmod = 32,
    chown = 33,
    chown32 = 34,
    chroot = 35,
    clock_adjtime = 36,
    clock_getres = 37,
    clock_gettime = 38,
    clock_nanosleep = 39,
    clock_settime = 40,
    clone = 41,
    clone3 = 42,
    close = 43,
    connect = 44,
    copy_file_range = 45,
    creat = 46,
    create_module = 47,
    delete_module = 48,
    dup = 49,
    dup2 = 50,
    dup3 = 51,
    epoll_create = 52,
    epoll_create1 = 53,
    epoll_ctl = 54,
    epoll_ctl_old = 55,
    epoll_pwait = 56,
    epoll_wait = 57,
    epoll_wait_old = 58,
    eventfd = 59,
    eventfd2 = 60,
    execve = 61,
    execveat = 62,
    exit = 63,
    exit_group = 64,
    faccessat = 65,
    faccessat2 = 66,
    fadvise64 = 67,
    fadvise64_64 = 68,
    fallocate = 69,
    fanotify_init = 70,
    fanotify_mark = 71,
    fchdir = 72,
    fchmod = 73,
    fchmodat = 74,
    fchmodat2 = 75,
    fchown = 76,
    fchown32 = 77,
    fchownat = 78,
    fcntl = 79,
    fcntl64 = 80,
    fdatasync = 81,
    fgetxattr = 82,
    finit_module = 83,
    flistxattr = 84,
    flock = 85,
    fork = 86,
    fremovexattr = 87,
    fsconfig = 88,
    fsetxattr = 89,
    fsmount = 90,
    fsopen = 91,
    fspick = 92,
    fstat = 93,
    fstat64 = 94,
    fstatat64 = 95,
    fstatfs = 96,
    fstatfs64 = 97,
    fsync = 98,
    ftime = 99,
    ftruncate = 100,
    ftruncate64 = 101,
    futex = 102,
    futimesat = 103,
    get_kernel_syms = 104,
    get_mempolicy = 105,
    get_robust_list = 106,
    get_thread_area = 107,
    getcpu = 108,
    getcwd = 109,
    getdents = 110,
    getdents64 = 111,
    getegid = 112,
    getegid32 = 113,
    geteuid = 114,
    geteuid32 = 115,
    getgid = 116,
    getgid32 = 117,
    getgroups = 118,
    getgroups32 = 119,
    getitimer = 120,
    getpeername = 121,
    getpgid = 122,
    getpgrp = 123,
    getpid = 124,
    getpmsg = 125,
    getppid = 126,
    getpriority = 127,
    getrandom = 128,
    getresgid = 129,
    getresgid32 = 130,
    getresuid = 131,
    getresuid32 = 132,
    getrlimit = 133,
    getrusage = 134,
    getsid = 135,
    getsockname = 136,
    getsockopt = 137,
    gettid = 138,
    gettimeofday = 139,
    getuid = 140,
    getuid32 = 141,
    getxattr = 142,
    gtty = 143,
    idle = 144,
    init_module = 145,
    inotify_add_watch = 146,
    inotify_init = 147,
    inotify_init1 = 148,
    inotify_rm_watch = 149,
    io_cancel = 150,
    io_destroy = 151,
    io_getevents = 152,
    io_setup = 153,
    io_submit = 154,
    ioctl = 155,
    ioperm = 156,
    iopl = 157,
    ioprio_get = 158,
    ioprio_set = 159,
    ipc = 160,
    kcmp = 161,
    kexec_file_load = 162,
    kexec_load = 163,
    keyctl = 164,
    kill = 165,
    lchown = 166,
    lchown32 = 167,
    lgetxattr = 168,
    link = 169,
    linkat = 170,
    listen = 171,
    listxattr = 172,
    llistxattr = 173,
    lock = 174,
    lookup_dcookie = 175,
    lremovexattr = 176,
    lseek = 177,
    lsetxattr = 178,
    lstat = 179,
    lstat64 = 180,
    madvise = 181,
    mbind = 182,
    membarrier = 183,
    memfd_create = 184,
    migrate_pages = 185,
    mincore = 186,
    mkdir = 187,
    mkdirat = 188,
    mknod = 189,
    mknodat = 190,
    mlock = 191,
    mlock2 = 192,
    mlockall = 193,
    mmap = 194,
    mmap2 = 195,
    modify_ldt = 196,
    mount = 197,
    mount_setattr = 198,
    move_mount = 199,
    move_pages = 200,
    mprotect = 201,
    mpx = 202,
    mq_getsetattr = 203,
    mq_notify = 204,
    mq_open = 205,
    mq_timedreceive = 206,
    mq_timedsend = 207,
    mq_unlink = 208,
    mremap = 209,
    msgctl = 210,
    msgget = 211,
    msgrcv = 212,
    msgsnd = 213,
    msync = 214,
    munlock = 215,
    munlockall = 216,
    munmap = 217,
    name_to_handle_at = 218,
    nanosleep = 219,
    newfstatat = 220,
    nfsservctl = 221,
    nice = 222,
    oldfstat = 223,
    oldlstat = 224,
    oldolduname = 225,
    oldstat = 226,
    olduname = 227,
    open = 228,
    open_by_handle_at = 229,
    open_tree = 230,
    open_tree_attr = 231,
    openat = 232,
    openat2 = 233,
    pause = 234,
    pciconfig_iobase = 235,
    pciconfig_read = 236,
    pciconfig_write = 237,
    perf_event_open = 238,
    personality = 239,
    pipe = 240,
    pipe2 = 241,
    pivot_root = 242,
    pkey_alloc = 243,
    pkey_free = 244,
    pkey_mprotect = 245,
    poll = 246,
    ppoll = 247,
    prctl = 248,
    pread64 = 249,
    preadv = 250,
    preadv2 = 251,
    prlimit64 = 252,
    process_vm_readv = 253,
    process_vm_writev = 254,
    prof = 255,
    profil = 256,
    pselect6 = 257,
    ptrace = 258,
    putpmsg = 259,
    pwrite64 = 260,
    pwritev = 261,
    pwritev2 = 262,
    query_module = 263,
    quotactl = 264,
    read = 265,
    readahead = 266,
    readdir = 267,
    readlink = 268,
    readlinkat = 269,
    readv = 270,
    reboot = 271,
    recv = 272,
    recvfrom = 273,
    recvmmsg = 274,
    recvmmsg_time64 = 275,
    recvmsg = 276,
    remap_file_pages = 277,
    removexattr = 278,
    rename = 279,
    renameat = 280,
    renameat2 = 281,
    request_key = 282,
    restart_syscall = 283,
    rmdir = 284,
    rt_sigaction = 285,
    rt_sigpending = 286,
    rt_sigprocmask = 287,
    rt_sigqueueinfo = 288,
    rt_sigreturn = 289,
    rt_sigsuspend = 290,
    rt_sigtimedwait = 291,
    rt_tgsigqueueinfo = 292,
    sched_get_priority_max = 293,
    sched_get_priority_min = 294,
    sched_getaffinity = 295,
    sched_getattr = 296,
    sched_getparam = 297,
    sched_getscheduler = 298,
    sched_rr_get_interval = 299,
    sched_setaffinity = 300,
    sched_setattr = 301,
    sched_setparam = 302,
    sched_setscheduler = 303,
    sched_yield = 304,
    seccomp = 305,
    security = 306,
    select = 307,
    semctl = 308,
    semget = 309,
    semop = 310,
    semtimedop = 311,
    send = 312,
    sendfile = 313,
    sendfile64 = 314,
    sendmmsg = 315,
    sendmsg = 316,
    sendto = 317,
    set_mempolicy = 318,
    set_robust_list = 319,
    set_thread_area = 320,
    set_tid_address = 321,
    setdomainname = 322,
    setfsgid = 323,
    setfsgid32 = 324,
    setfsuid = 325,
    setfsuid32 = 326,
    setgid = 327,
    setgid32 = 328,
    setgroups = 329,
    setgroups32 = 330,
    sethostname = 331,
    setitimer = 332,
    setns = 333,
    setpgid = 334,
    setpriority = 335,
    setregid = 336,
    setregid32 = 337,
    setresgid = 338,
    setresgid32 = 339,
    setresuid = 340,
    setresuid32 = 341,
    setreuid = 342,
    setreuid32 = 343,
    setrlimit = 344,
    setsid = 345,
    setsockopt = 346,
    settimeofday = 347,
    setuid = 348,
    setuid32 = 349,
    setxattr = 350,
    sgetmask = 351,
    shmat = 352,
    shmctl = 353,
    shmdt = 354,
    shmget = 355,
    shutdown = 356,
    sigaction = 357,
    sigaltstack = 358,
    signal = 359,
    signalfd = 360,
    signalfd4 = 361,
    sigpending = 362,
    sigprocmask = 363,
    sigreturn = 364,
    sigsuspend = 365,
    socket = 366,
    socketcall = 367,
    socketpair = 368,
    splice = 369,
    ssetmask = 370,
    stat = 371,
    stat64 = 372,
    statfs = 373,
    statfs64 = 374,
    statx = 375,
    stime = 376,
    stty = 377,
    swapoff = 378,
    swapon = 379,
    symlink = 380,
    symlinkat = 381,
    sync = 382,
    sync_file_range = 383,
    sync_file_range2 = 384,
    syncfs = 385,
    sysfs = 386,
    sysinfo = 387,
    syslog = 388,
    tee = 389,
    tgkill = 390,
    time = 391,
    timer_create = 392,
    timer_delete = 393,
    timer_getoverrun = 394,
    timer_gettime = 395,
    timer_settime = 396,
    timerfd_create = 397,
    timerfd_gettime = 398,
    timerfd_settime = 399,
    times = 400,
    tkill = 401,
    truncate = 402,
    truncate64 = 403,
    tuxcall = 404,
    ugetrlimit = 405,
    ulimit = 406,
    umask = 407,
    umount = 408,
    umount2 = 409,
    uname = 410,
    unlink = 411,
    unlinkat = 412,
    unshare = 413,
    uselib = 414,
    userfaultfd = 415,
    ustat = 416,
    utime = 417,
    utimensat = 418,
    utimes = 419,
    vfork = 420,
    vhangup = 421,
    vm86 = 422,
    vm86old = 423,
    vmsplice = 424,
    vserver = 425,
    wait4 = 426,
    waitid = 427,
    waitpid = 428,
    write = 429,
    writev = 430,
    x32_execve = 431,
    x32_get_robust_list = 432,
    x32_ioctl = 433,
    x32_kexec_load = 434,
    x32_move_pages = 435,
    x32_mq_notify = 436,
    x32_preadv = 437,
    x32_process_vm_readv = 438,
    x32_process_vm_writev = 439,
    x32_ptrace = 440,
    x32_pwritev = 441,
    x32_readv = 442,
    x32_recvfrom = 443,
    x32_recvmmsg = 444,
    x32_recvmsg = 445,
    x32_rt_sigaction = 446,
    x32_rt_sigpending = 447,
    x32_rt_sigqueueinfo = 448,
    x32_rt_sigreturn = 449,
    x32_rt_sigtimedwait = 450,
    x32_rt_tgsigqueueinfo = 451,
    x32_sendmmsg = 452,
    x32_sendmsg = 453,
    x32_set_robust_list = 454,
    x32_sigaltstack = 455,
    x32_timer_create = 456,
    x32_vmsplice = 457,
    x32_waitid = 458,
    x32_writev = 459,
    NB_SYSNUM = 460,
}

pub const PR_void: Sysnum = Sysnum::Void;
pub const PR_NB_SYSNUM: Sysnum = Sysnum::NB_SYSNUM;

pub const PR_ARM_BASE: Sysnum = Sysnum::ARM_BASE;
pub const PR_ARM_breakpoint: Sysnum = Sysnum::ARM_breakpoint;
pub const PR_ARM_cacheflush: Sysnum = Sysnum::ARM_cacheflush;
pub const PR_ARM_set_tls: Sysnum = Sysnum::ARM_set_tls;
pub const PR_ARM_usr26: Sysnum = Sysnum::ARM_usr26;
pub const PR_ARM_usr32: Sysnum = Sysnum::ARM_usr32;
pub const PR_X32_SYSCALL_BIT: Sysnum = Sysnum::X32_SYSCALL_BIT;
pub const PR__llseek: Sysnum = Sysnum::_llseek;
pub const PR__newselect: Sysnum = Sysnum::_newselect;
pub const PR__sysctl: Sysnum = Sysnum::_sysctl;
pub const PR_accept: Sysnum = Sysnum::accept;
pub const PR_accept4: Sysnum = Sysnum::accept4;
pub const PR_access: Sysnum = Sysnum::access;
pub const PR_acct: Sysnum = Sysnum::acct;
pub const PR_add_key: Sysnum = Sysnum::add_key;
pub const PR_adjtimex: Sysnum = Sysnum::adjtimex;
pub const PR_afs_syscall: Sysnum = Sysnum::afs_syscall;
pub const PR_alarm: Sysnum = Sysnum::alarm;
pub const PR_arch_prctl: Sysnum = Sysnum::arch_prctl;
pub const PR_arch_specific_syscall: Sysnum = Sysnum::arch_specific_syscall;
pub const PR_arm_fadvise64_64: Sysnum = Sysnum::arm_fadvise64_64;
pub const PR_arm_sync_file_range: Sysnum = Sysnum::arm_sync_file_range;
pub const PR_bdflush: Sysnum = Sysnum::bdflush;
pub const PR_bind: Sysnum = Sysnum::bind;
pub const PR_bpf: Sysnum = Sysnum::bpf;
pub const PR_break: Sysnum = Sysnum::break_;
pub const PR_brk: Sysnum = Sysnum::brk;
pub const PR_cacheflush: Sysnum = Sysnum::cacheflush;
pub const PR_capget: Sysnum = Sysnum::capget;
pub const PR_capset: Sysnum = Sysnum::capset;
pub const PR_chdir: Sysnum = Sysnum::chdir;
pub const PR_chmod: Sysnum = Sysnum::chmod;
pub const PR_chown: Sysnum = Sysnum::chown;
pub const PR_chown32: Sysnum = Sysnum::chown32;
pub const PR_chroot: Sysnum = Sysnum::chroot;
pub const PR_clock_adjtime: Sysnum = Sysnum::clock_adjtime;
pub const PR_clock_getres: Sysnum = Sysnum::clock_getres;
pub const PR_clock_gettime: Sysnum = Sysnum::clock_gettime;
pub const PR_clock_nanosleep: Sysnum = Sysnum::clock_nanosleep;
pub const PR_clock_settime: Sysnum = Sysnum::clock_settime;
pub const PR_clone: Sysnum = Sysnum::clone;
pub const PR_clone3: Sysnum = Sysnum::clone3;
pub const PR_close: Sysnum = Sysnum::close;
pub const PR_connect: Sysnum = Sysnum::connect;
pub const PR_copy_file_range: Sysnum = Sysnum::copy_file_range;
pub const PR_creat: Sysnum = Sysnum::creat;
pub const PR_create_module: Sysnum = Sysnum::create_module;
pub const PR_delete_module: Sysnum = Sysnum::delete_module;
pub const PR_dup: Sysnum = Sysnum::dup;
pub const PR_dup2: Sysnum = Sysnum::dup2;
pub const PR_dup3: Sysnum = Sysnum::dup3;
pub const PR_epoll_create: Sysnum = Sysnum::epoll_create;
pub const PR_epoll_create1: Sysnum = Sysnum::epoll_create1;
pub const PR_epoll_ctl: Sysnum = Sysnum::epoll_ctl;
pub const PR_epoll_ctl_old: Sysnum = Sysnum::epoll_ctl_old;
pub const PR_epoll_pwait: Sysnum = Sysnum::epoll_pwait;
pub const PR_epoll_wait: Sysnum = Sysnum::epoll_wait;
pub const PR_epoll_wait_old: Sysnum = Sysnum::epoll_wait_old;
pub const PR_eventfd: Sysnum = Sysnum::eventfd;
pub const PR_eventfd2: Sysnum = Sysnum::eventfd2;
pub const PR_execve: Sysnum = Sysnum::execve;
pub const PR_execveat: Sysnum = Sysnum::execveat;
pub const PR_exit: Sysnum = Sysnum::exit;
pub const PR_exit_group: Sysnum = Sysnum::exit_group;
pub const PR_faccessat: Sysnum = Sysnum::faccessat;
pub const PR_faccessat2: Sysnum = Sysnum::faccessat2;
pub const PR_fadvise64: Sysnum = Sysnum::fadvise64;
pub const PR_fadvise64_64: Sysnum = Sysnum::fadvise64_64;
pub const PR_fallocate: Sysnum = Sysnum::fallocate;
pub const PR_fanotify_init: Sysnum = Sysnum::fanotify_init;
pub const PR_fanotify_mark: Sysnum = Sysnum::fanotify_mark;
pub const PR_fchdir: Sysnum = Sysnum::fchdir;
pub const PR_fchmod: Sysnum = Sysnum::fchmod;
pub const PR_fchmodat: Sysnum = Sysnum::fchmodat;
pub const PR_fchmodat2: Sysnum = Sysnum::fchmodat2;
pub const PR_fchown: Sysnum = Sysnum::fchown;
pub const PR_fchown32: Sysnum = Sysnum::fchown32;
pub const PR_fchownat: Sysnum = Sysnum::fchownat;
pub const PR_fcntl: Sysnum = Sysnum::fcntl;
pub const PR_fcntl64: Sysnum = Sysnum::fcntl64;
pub const PR_fdatasync: Sysnum = Sysnum::fdatasync;
pub const PR_fgetxattr: Sysnum = Sysnum::fgetxattr;
pub const PR_finit_module: Sysnum = Sysnum::finit_module;
pub const PR_flistxattr: Sysnum = Sysnum::flistxattr;
pub const PR_flock: Sysnum = Sysnum::flock;
pub const PR_fork: Sysnum = Sysnum::fork;
pub const PR_fremovexattr: Sysnum = Sysnum::fremovexattr;
pub const PR_fsconfig: Sysnum = Sysnum::fsconfig;
pub const PR_fsetxattr: Sysnum = Sysnum::fsetxattr;
pub const PR_fsmount: Sysnum = Sysnum::fsmount;
pub const PR_fsopen: Sysnum = Sysnum::fsopen;
pub const PR_fspick: Sysnum = Sysnum::fspick;
pub const PR_fstat: Sysnum = Sysnum::fstat;
pub const PR_fstat64: Sysnum = Sysnum::fstat64;
pub const PR_fstatat64: Sysnum = Sysnum::fstatat64;
pub const PR_fstatfs: Sysnum = Sysnum::fstatfs;
pub const PR_fstatfs64: Sysnum = Sysnum::fstatfs64;
pub const PR_fsync: Sysnum = Sysnum::fsync;
pub const PR_ftime: Sysnum = Sysnum::ftime;
pub const PR_ftruncate: Sysnum = Sysnum::ftruncate;
pub const PR_ftruncate64: Sysnum = Sysnum::ftruncate64;
pub const PR_futex: Sysnum = Sysnum::futex;
pub const PR_futimesat: Sysnum = Sysnum::futimesat;
pub const PR_get_kernel_syms: Sysnum = Sysnum::get_kernel_syms;
pub const PR_get_mempolicy: Sysnum = Sysnum::get_mempolicy;
pub const PR_get_robust_list: Sysnum = Sysnum::get_robust_list;
pub const PR_get_thread_area: Sysnum = Sysnum::get_thread_area;
pub const PR_getcpu: Sysnum = Sysnum::getcpu;
pub const PR_getcwd: Sysnum = Sysnum::getcwd;
pub const PR_getdents: Sysnum = Sysnum::getdents;
pub const PR_getdents64: Sysnum = Sysnum::getdents64;
pub const PR_getegid: Sysnum = Sysnum::getegid;
pub const PR_getegid32: Sysnum = Sysnum::getegid32;
pub const PR_geteuid: Sysnum = Sysnum::geteuid;
pub const PR_geteuid32: Sysnum = Sysnum::geteuid32;
pub const PR_getgid: Sysnum = Sysnum::getgid;
pub const PR_getgid32: Sysnum = Sysnum::getgid32;
pub const PR_getgroups: Sysnum = Sysnum::getgroups;
pub const PR_getgroups32: Sysnum = Sysnum::getgroups32;
pub const PR_getitimer: Sysnum = Sysnum::getitimer;
pub const PR_getpeername: Sysnum = Sysnum::getpeername;
pub const PR_getpgid: Sysnum = Sysnum::getpgid;
pub const PR_getpgrp: Sysnum = Sysnum::getpgrp;
pub const PR_getpid: Sysnum = Sysnum::getpid;
pub const PR_getpmsg: Sysnum = Sysnum::getpmsg;
pub const PR_getppid: Sysnum = Sysnum::getppid;
pub const PR_getpriority: Sysnum = Sysnum::getpriority;
pub const PR_getrandom: Sysnum = Sysnum::getrandom;
pub const PR_getresgid: Sysnum = Sysnum::getresgid;
pub const PR_getresgid32: Sysnum = Sysnum::getresgid32;
pub const PR_getresuid: Sysnum = Sysnum::getresuid;
pub const PR_getresuid32: Sysnum = Sysnum::getresuid32;
pub const PR_getrlimit: Sysnum = Sysnum::getrlimit;
pub const PR_getrusage: Sysnum = Sysnum::getrusage;
pub const PR_getsid: Sysnum = Sysnum::getsid;
pub const PR_getsockname: Sysnum = Sysnum::getsockname;
pub const PR_getsockopt: Sysnum = Sysnum::getsockopt;
pub const PR_gettid: Sysnum = Sysnum::gettid;
pub const PR_gettimeofday: Sysnum = Sysnum::gettimeofday;
pub const PR_getuid: Sysnum = Sysnum::getuid;
pub const PR_getuid32: Sysnum = Sysnum::getuid32;
pub const PR_getxattr: Sysnum = Sysnum::getxattr;
pub const PR_gtty: Sysnum = Sysnum::gtty;
pub const PR_idle: Sysnum = Sysnum::idle;
pub const PR_init_module: Sysnum = Sysnum::init_module;
pub const PR_inotify_add_watch: Sysnum = Sysnum::inotify_add_watch;
pub const PR_inotify_init: Sysnum = Sysnum::inotify_init;
pub const PR_inotify_init1: Sysnum = Sysnum::inotify_init1;
pub const PR_inotify_rm_watch: Sysnum = Sysnum::inotify_rm_watch;
pub const PR_io_cancel: Sysnum = Sysnum::io_cancel;
pub const PR_io_destroy: Sysnum = Sysnum::io_destroy;
pub const PR_io_getevents: Sysnum = Sysnum::io_getevents;
pub const PR_io_setup: Sysnum = Sysnum::io_setup;
pub const PR_io_submit: Sysnum = Sysnum::io_submit;
pub const PR_ioctl: Sysnum = Sysnum::ioctl;
pub const PR_ioperm: Sysnum = Sysnum::ioperm;
pub const PR_iopl: Sysnum = Sysnum::iopl;
pub const PR_ioprio_get: Sysnum = Sysnum::ioprio_get;
pub const PR_ioprio_set: Sysnum = Sysnum::ioprio_set;
pub const PR_ipc: Sysnum = Sysnum::ipc;
pub const PR_kcmp: Sysnum = Sysnum::kcmp;
pub const PR_kexec_file_load: Sysnum = Sysnum::kexec_file_load;
pub const PR_kexec_load: Sysnum = Sysnum::kexec_load;
pub const PR_keyctl: Sysnum = Sysnum::keyctl;
pub const PR_kill: Sysnum = Sysnum::kill;
pub const PR_lchown: Sysnum = Sysnum::lchown;
pub const PR_lchown32: Sysnum = Sysnum::lchown32;
pub const PR_lgetxattr: Sysnum = Sysnum::lgetxattr;
pub const PR_link: Sysnum = Sysnum::link;
pub const PR_linkat: Sysnum = Sysnum::linkat;
pub const PR_listen: Sysnum = Sysnum::listen;
pub const PR_listxattr: Sysnum = Sysnum::listxattr;
pub const PR_llistxattr: Sysnum = Sysnum::llistxattr;
pub const PR_lock: Sysnum = Sysnum::lock;
pub const PR_lookup_dcookie: Sysnum = Sysnum::lookup_dcookie;
pub const PR_lremovexattr: Sysnum = Sysnum::lremovexattr;
pub const PR_lseek: Sysnum = Sysnum::lseek;
pub const PR_lsetxattr: Sysnum = Sysnum::lsetxattr;
pub const PR_lstat: Sysnum = Sysnum::lstat;
pub const PR_lstat64: Sysnum = Sysnum::lstat64;
pub const PR_madvise: Sysnum = Sysnum::madvise;
pub const PR_mbind: Sysnum = Sysnum::mbind;
pub const PR_membarrier: Sysnum = Sysnum::membarrier;
pub const PR_memfd_create: Sysnum = Sysnum::memfd_create;
pub const PR_migrate_pages: Sysnum = Sysnum::migrate_pages;
pub const PR_mincore: Sysnum = Sysnum::mincore;
pub const PR_mkdir: Sysnum = Sysnum::mkdir;
pub const PR_mkdirat: Sysnum = Sysnum::mkdirat;
pub const PR_mknod: Sysnum = Sysnum::mknod;
pub const PR_mknodat: Sysnum = Sysnum::mknodat;
pub const PR_mlock: Sysnum = Sysnum::mlock;
pub const PR_mlock2: Sysnum = Sysnum::mlock2;
pub const PR_mlockall: Sysnum = Sysnum::mlockall;
pub const PR_mmap: Sysnum = Sysnum::mmap;
pub const PR_mmap2: Sysnum = Sysnum::mmap2;
pub const PR_modify_ldt: Sysnum = Sysnum::modify_ldt;
pub const PR_mount: Sysnum = Sysnum::mount;
pub const PR_mount_setattr: Sysnum = Sysnum::mount_setattr;
pub const PR_move_mount: Sysnum = Sysnum::move_mount;
pub const PR_move_pages: Sysnum = Sysnum::move_pages;
pub const PR_mprotect: Sysnum = Sysnum::mprotect;
pub const PR_mpx: Sysnum = Sysnum::mpx;
pub const PR_mq_getsetattr: Sysnum = Sysnum::mq_getsetattr;
pub const PR_mq_notify: Sysnum = Sysnum::mq_notify;
pub const PR_mq_open: Sysnum = Sysnum::mq_open;
pub const PR_mq_timedreceive: Sysnum = Sysnum::mq_timedreceive;
pub const PR_mq_timedsend: Sysnum = Sysnum::mq_timedsend;
pub const PR_mq_unlink: Sysnum = Sysnum::mq_unlink;
pub const PR_mremap: Sysnum = Sysnum::mremap;
pub const PR_msgctl: Sysnum = Sysnum::msgctl;
pub const PR_msgget: Sysnum = Sysnum::msgget;
pub const PR_msgrcv: Sysnum = Sysnum::msgrcv;
pub const PR_msgsnd: Sysnum = Sysnum::msgsnd;
pub const PR_msync: Sysnum = Sysnum::msync;
pub const PR_munlock: Sysnum = Sysnum::munlock;
pub const PR_munlockall: Sysnum = Sysnum::munlockall;
pub const PR_munmap: Sysnum = Sysnum::munmap;
pub const PR_name_to_handle_at: Sysnum = Sysnum::name_to_handle_at;
pub const PR_nanosleep: Sysnum = Sysnum::nanosleep;
pub const PR_newfstatat: Sysnum = Sysnum::newfstatat;
pub const PR_nfsservctl: Sysnum = Sysnum::nfsservctl;
pub const PR_nice: Sysnum = Sysnum::nice;
pub const PR_oldfstat: Sysnum = Sysnum::oldfstat;
pub const PR_oldlstat: Sysnum = Sysnum::oldlstat;
pub const PR_oldolduname: Sysnum = Sysnum::oldolduname;
pub const PR_oldstat: Sysnum = Sysnum::oldstat;
pub const PR_olduname: Sysnum = Sysnum::olduname;
pub const PR_open: Sysnum = Sysnum::open;
pub const PR_open_by_handle_at: Sysnum = Sysnum::open_by_handle_at;
pub const PR_open_tree: Sysnum = Sysnum::open_tree;
pub const PR_open_tree_attr: Sysnum = Sysnum::open_tree_attr;
pub const PR_openat: Sysnum = Sysnum::openat;
pub const PR_openat2: Sysnum = Sysnum::openat2;
pub const PR_pause: Sysnum = Sysnum::pause;
pub const PR_pciconfig_iobase: Sysnum = Sysnum::pciconfig_iobase;
pub const PR_pciconfig_read: Sysnum = Sysnum::pciconfig_read;
pub const PR_pciconfig_write: Sysnum = Sysnum::pciconfig_write;
pub const PR_perf_event_open: Sysnum = Sysnum::perf_event_open;
pub const PR_personality: Sysnum = Sysnum::personality;
pub const PR_pipe: Sysnum = Sysnum::pipe;
pub const PR_pipe2: Sysnum = Sysnum::pipe2;
pub const PR_pivot_root: Sysnum = Sysnum::pivot_root;
pub const PR_pkey_alloc: Sysnum = Sysnum::pkey_alloc;
pub const PR_pkey_free: Sysnum = Sysnum::pkey_free;
pub const PR_pkey_mprotect: Sysnum = Sysnum::pkey_mprotect;
pub const PR_poll: Sysnum = Sysnum::poll;
pub const PR_ppoll: Sysnum = Sysnum::ppoll;
pub const PR_prctl: Sysnum = Sysnum::prctl;
pub const PR_pread64: Sysnum = Sysnum::pread64;
pub const PR_preadv: Sysnum = Sysnum::preadv;
pub const PR_preadv2: Sysnum = Sysnum::preadv2;
pub const PR_prlimit64: Sysnum = Sysnum::prlimit64;
pub const PR_process_vm_readv: Sysnum = Sysnum::process_vm_readv;
pub const PR_process_vm_writev: Sysnum = Sysnum::process_vm_writev;
pub const PR_prof: Sysnum = Sysnum::prof;
pub const PR_profil: Sysnum = Sysnum::profil;
pub const PR_pselect6: Sysnum = Sysnum::pselect6;
pub const PR_ptrace: Sysnum = Sysnum::ptrace;
pub const PR_putpmsg: Sysnum = Sysnum::putpmsg;
pub const PR_pwrite64: Sysnum = Sysnum::pwrite64;
pub const PR_pwritev: Sysnum = Sysnum::pwritev;
pub const PR_pwritev2: Sysnum = Sysnum::pwritev2;
pub const PR_query_module: Sysnum = Sysnum::query_module;
pub const PR_quotactl: Sysnum = Sysnum::quotactl;
pub const PR_read: Sysnum = Sysnum::read;
pub const PR_readahead: Sysnum = Sysnum::readahead;
pub const PR_readdir: Sysnum = Sysnum::readdir;
pub const PR_readlink: Sysnum = Sysnum::readlink;
pub const PR_readlinkat: Sysnum = Sysnum::readlinkat;
pub const PR_readv: Sysnum = Sysnum::readv;
pub const PR_reboot: Sysnum = Sysnum::reboot;
pub const PR_recv: Sysnum = Sysnum::recv;
pub const PR_recvfrom: Sysnum = Sysnum::recvfrom;
pub const PR_recvmmsg: Sysnum = Sysnum::recvmmsg;
pub const PR_recvmmsg_time64: Sysnum = Sysnum::recvmmsg_time64;
pub const PR_recvmsg: Sysnum = Sysnum::recvmsg;
pub const PR_remap_file_pages: Sysnum = Sysnum::remap_file_pages;
pub const PR_removexattr: Sysnum = Sysnum::removexattr;
pub const PR_rename: Sysnum = Sysnum::rename;
pub const PR_renameat: Sysnum = Sysnum::renameat;
pub const PR_renameat2: Sysnum = Sysnum::renameat2;
pub const PR_request_key: Sysnum = Sysnum::request_key;
pub const PR_restart_syscall: Sysnum = Sysnum::restart_syscall;
pub const PR_rmdir: Sysnum = Sysnum::rmdir;
pub const PR_rt_sigaction: Sysnum = Sysnum::rt_sigaction;
pub const PR_rt_sigpending: Sysnum = Sysnum::rt_sigpending;
pub const PR_rt_sigprocmask: Sysnum = Sysnum::rt_sigprocmask;
pub const PR_rt_sigqueueinfo: Sysnum = Sysnum::rt_sigqueueinfo;
pub const PR_rt_sigreturn: Sysnum = Sysnum::rt_sigreturn;
pub const PR_rt_sigsuspend: Sysnum = Sysnum::rt_sigsuspend;
pub const PR_rt_sigtimedwait: Sysnum = Sysnum::rt_sigtimedwait;
pub const PR_rt_tgsigqueueinfo: Sysnum = Sysnum::rt_tgsigqueueinfo;
pub const PR_sched_get_priority_max: Sysnum = Sysnum::sched_get_priority_max;
pub const PR_sched_get_priority_min: Sysnum = Sysnum::sched_get_priority_min;
pub const PR_sched_getaffinity: Sysnum = Sysnum::sched_getaffinity;
pub const PR_sched_getattr: Sysnum = Sysnum::sched_getattr;
pub const PR_sched_getparam: Sysnum = Sysnum::sched_getparam;
pub const PR_sched_getscheduler: Sysnum = Sysnum::sched_getscheduler;
pub const PR_sched_rr_get_interval: Sysnum = Sysnum::sched_rr_get_interval;
pub const PR_sched_setaffinity: Sysnum = Sysnum::sched_setaffinity;
pub const PR_sched_setattr: Sysnum = Sysnum::sched_setattr;
pub const PR_sched_setparam: Sysnum = Sysnum::sched_setparam;
pub const PR_sched_setscheduler: Sysnum = Sysnum::sched_setscheduler;
pub const PR_sched_yield: Sysnum = Sysnum::sched_yield;
pub const PR_seccomp: Sysnum = Sysnum::seccomp;
pub const PR_security: Sysnum = Sysnum::security;
pub const PR_select: Sysnum = Sysnum::select;
pub const PR_semctl: Sysnum = Sysnum::semctl;
pub const PR_semget: Sysnum = Sysnum::semget;
pub const PR_semop: Sysnum = Sysnum::semop;
pub const PR_semtimedop: Sysnum = Sysnum::semtimedop;
pub const PR_send: Sysnum = Sysnum::send;
pub const PR_sendfile: Sysnum = Sysnum::sendfile;
pub const PR_sendfile64: Sysnum = Sysnum::sendfile64;
pub const PR_sendmmsg: Sysnum = Sysnum::sendmmsg;
pub const PR_sendmsg: Sysnum = Sysnum::sendmsg;
pub const PR_sendto: Sysnum = Sysnum::sendto;
pub const PR_set_mempolicy: Sysnum = Sysnum::set_mempolicy;
pub const PR_set_robust_list: Sysnum = Sysnum::set_robust_list;
pub const PR_set_thread_area: Sysnum = Sysnum::set_thread_area;
pub const PR_set_tid_address: Sysnum = Sysnum::set_tid_address;
pub const PR_setdomainname: Sysnum = Sysnum::setdomainname;
pub const PR_setfsgid: Sysnum = Sysnum::setfsgid;
pub const PR_setfsgid32: Sysnum = Sysnum::setfsgid32;
pub const PR_setfsuid: Sysnum = Sysnum::setfsuid;
pub const PR_setfsuid32: Sysnum = Sysnum::setfsuid32;
pub const PR_setgid: Sysnum = Sysnum::setgid;
pub const PR_setgid32: Sysnum = Sysnum::setgid32;
pub const PR_setgroups: Sysnum = Sysnum::setgroups;
pub const PR_setgroups32: Sysnum = Sysnum::setgroups32;
pub const PR_sethostname: Sysnum = Sysnum::sethostname;
pub const PR_setitimer: Sysnum = Sysnum::setitimer;
pub const PR_setns: Sysnum = Sysnum::setns;
pub const PR_setpgid: Sysnum = Sysnum::setpgid;
pub const PR_setpriority: Sysnum = Sysnum::setpriority;
pub const PR_setregid: Sysnum = Sysnum::setregid;
pub const PR_setregid32: Sysnum = Sysnum::setregid32;
pub const PR_setresgid: Sysnum = Sysnum::setresgid;
pub const PR_setresgid32: Sysnum = Sysnum::setresgid32;
pub const PR_setresuid: Sysnum = Sysnum::setresuid;
pub const PR_setresuid32: Sysnum = Sysnum::setresuid32;
pub const PR_setreuid: Sysnum = Sysnum::setreuid;
pub const PR_setreuid32: Sysnum = Sysnum::setreuid32;
pub const PR_setrlimit: Sysnum = Sysnum::setrlimit;
pub const PR_setsid: Sysnum = Sysnum::setsid;
pub const PR_setsockopt: Sysnum = Sysnum::setsockopt;
pub const PR_settimeofday: Sysnum = Sysnum::settimeofday;
pub const PR_setuid: Sysnum = Sysnum::setuid;
pub const PR_setuid32: Sysnum = Sysnum::setuid32;
pub const PR_setxattr: Sysnum = Sysnum::setxattr;
pub const PR_sgetmask: Sysnum = Sysnum::sgetmask;
pub const PR_shmat: Sysnum = Sysnum::shmat;
pub const PR_shmctl: Sysnum = Sysnum::shmctl;
pub const PR_shmdt: Sysnum = Sysnum::shmdt;
pub const PR_shmget: Sysnum = Sysnum::shmget;
pub const PR_shutdown: Sysnum = Sysnum::shutdown;
pub const PR_sigaction: Sysnum = Sysnum::sigaction;
pub const PR_sigaltstack: Sysnum = Sysnum::sigaltstack;
pub const PR_signal: Sysnum = Sysnum::signal;
pub const PR_signalfd: Sysnum = Sysnum::signalfd;
pub const PR_signalfd4: Sysnum = Sysnum::signalfd4;
pub const PR_sigpending: Sysnum = Sysnum::sigpending;
pub const PR_sigprocmask: Sysnum = Sysnum::sigprocmask;
pub const PR_sigreturn: Sysnum = Sysnum::sigreturn;
pub const PR_sigsuspend: Sysnum = Sysnum::sigsuspend;
pub const PR_socket: Sysnum = Sysnum::socket;
pub const PR_socketcall: Sysnum = Sysnum::socketcall;
pub const PR_socketpair: Sysnum = Sysnum::socketpair;
pub const PR_splice: Sysnum = Sysnum::splice;
pub const PR_ssetmask: Sysnum = Sysnum::ssetmask;
pub const PR_stat: Sysnum = Sysnum::stat;
pub const PR_stat64: Sysnum = Sysnum::stat64;
pub const PR_statfs: Sysnum = Sysnum::statfs;
pub const PR_statfs64: Sysnum = Sysnum::statfs64;
pub const PR_statx: Sysnum = Sysnum::statx;
pub const PR_stime: Sysnum = Sysnum::stime;
pub const PR_stty: Sysnum = Sysnum::stty;
pub const PR_swapoff: Sysnum = Sysnum::swapoff;
pub const PR_swapon: Sysnum = Sysnum::swapon;
pub const PR_symlink: Sysnum = Sysnum::symlink;
pub const PR_symlinkat: Sysnum = Sysnum::symlinkat;
pub const PR_sync: Sysnum = Sysnum::sync;
pub const PR_sync_file_range: Sysnum = Sysnum::sync_file_range;
pub const PR_sync_file_range2: Sysnum = Sysnum::sync_file_range2;
pub const PR_syncfs: Sysnum = Sysnum::syncfs;
pub const PR_sysfs: Sysnum = Sysnum::sysfs;
pub const PR_sysinfo: Sysnum = Sysnum::sysinfo;
pub const PR_syslog: Sysnum = Sysnum::syslog;
pub const PR_tee: Sysnum = Sysnum::tee;
pub const PR_tgkill: Sysnum = Sysnum::tgkill;
pub const PR_time: Sysnum = Sysnum::time;
pub const PR_timer_create: Sysnum = Sysnum::timer_create;
pub const PR_timer_delete: Sysnum = Sysnum::timer_delete;
pub const PR_timer_getoverrun: Sysnum = Sysnum::timer_getoverrun;
pub const PR_timer_gettime: Sysnum = Sysnum::timer_gettime;
pub const PR_timer_settime: Sysnum = Sysnum::timer_settime;
pub const PR_timerfd_create: Sysnum = Sysnum::timerfd_create;
pub const PR_timerfd_gettime: Sysnum = Sysnum::timerfd_gettime;
pub const PR_timerfd_settime: Sysnum = Sysnum::timerfd_settime;
pub const PR_times: Sysnum = Sysnum::times;
pub const PR_tkill: Sysnum = Sysnum::tkill;
pub const PR_truncate: Sysnum = Sysnum::truncate;
pub const PR_truncate64: Sysnum = Sysnum::truncate64;
pub const PR_tuxcall: Sysnum = Sysnum::tuxcall;
pub const PR_ugetrlimit: Sysnum = Sysnum::ugetrlimit;
pub const PR_ulimit: Sysnum = Sysnum::ulimit;
pub const PR_umask: Sysnum = Sysnum::umask;
pub const PR_umount: Sysnum = Sysnum::umount;
pub const PR_umount2: Sysnum = Sysnum::umount2;
pub const PR_uname: Sysnum = Sysnum::uname;
pub const PR_unlink: Sysnum = Sysnum::unlink;
pub const PR_unlinkat: Sysnum = Sysnum::unlinkat;
pub const PR_unshare: Sysnum = Sysnum::unshare;
pub const PR_uselib: Sysnum = Sysnum::uselib;
pub const PR_userfaultfd: Sysnum = Sysnum::userfaultfd;
pub const PR_ustat: Sysnum = Sysnum::ustat;
pub const PR_utime: Sysnum = Sysnum::utime;
pub const PR_utimensat: Sysnum = Sysnum::utimensat;
pub const PR_utimes: Sysnum = Sysnum::utimes;
pub const PR_vfork: Sysnum = Sysnum::vfork;
pub const PR_vhangup: Sysnum = Sysnum::vhangup;
pub const PR_vm86: Sysnum = Sysnum::vm86;
pub const PR_vm86old: Sysnum = Sysnum::vm86old;
pub const PR_vmsplice: Sysnum = Sysnum::vmsplice;
pub const PR_vserver: Sysnum = Sysnum::vserver;
pub const PR_wait4: Sysnum = Sysnum::wait4;
pub const PR_waitid: Sysnum = Sysnum::waitid;
pub const PR_waitpid: Sysnum = Sysnum::waitpid;
pub const PR_write: Sysnum = Sysnum::write;
pub const PR_writev: Sysnum = Sysnum::writev;
pub const PR_x32_execve: Sysnum = Sysnum::x32_execve;
pub const PR_x32_get_robust_list: Sysnum = Sysnum::x32_get_robust_list;
pub const PR_x32_ioctl: Sysnum = Sysnum::x32_ioctl;
pub const PR_x32_kexec_load: Sysnum = Sysnum::x32_kexec_load;
pub const PR_x32_move_pages: Sysnum = Sysnum::x32_move_pages;
pub const PR_x32_mq_notify: Sysnum = Sysnum::x32_mq_notify;
pub const PR_x32_preadv: Sysnum = Sysnum::x32_preadv;
pub const PR_x32_process_vm_readv: Sysnum = Sysnum::x32_process_vm_readv;
pub const PR_x32_process_vm_writev: Sysnum = Sysnum::x32_process_vm_writev;
pub const PR_x32_ptrace: Sysnum = Sysnum::x32_ptrace;
pub const PR_x32_pwritev: Sysnum = Sysnum::x32_pwritev;
pub const PR_x32_readv: Sysnum = Sysnum::x32_readv;
pub const PR_x32_recvfrom: Sysnum = Sysnum::x32_recvfrom;
pub const PR_x32_recvmmsg: Sysnum = Sysnum::x32_recvmmsg;
pub const PR_x32_recvmsg: Sysnum = Sysnum::x32_recvmsg;
pub const PR_x32_rt_sigaction: Sysnum = Sysnum::x32_rt_sigaction;
pub const PR_x32_rt_sigpending: Sysnum = Sysnum::x32_rt_sigpending;
pub const PR_x32_rt_sigqueueinfo: Sysnum = Sysnum::x32_rt_sigqueueinfo;
pub const PR_x32_rt_sigreturn: Sysnum = Sysnum::x32_rt_sigreturn;
pub const PR_x32_rt_sigtimedwait: Sysnum = Sysnum::x32_rt_sigtimedwait;
pub const PR_x32_rt_tgsigqueueinfo: Sysnum = Sysnum::x32_rt_tgsigqueueinfo;
pub const PR_x32_sendmmsg: Sysnum = Sysnum::x32_sendmmsg;
pub const PR_x32_sendmsg: Sysnum = Sysnum::x32_sendmsg;
pub const PR_x32_set_robust_list: Sysnum = Sysnum::x32_set_robust_list;
pub const PR_x32_sigaltstack: Sysnum = Sysnum::x32_sigaltstack;
pub const PR_x32_timer_create: Sysnum = Sysnum::x32_timer_create;
pub const PR_x32_vmsplice: Sysnum = Sysnum::x32_vmsplice;
pub const PR_x32_waitid: Sysnum = Sysnum::x32_waitid;
pub const PR_x32_writev: Sysnum = Sysnum::x32_writev;

/// `stringify_sysnum` names, indexed by `Sysnum as usize - 1`.
pub static NAMES: [&str; 459] = [
    "ARM_BASE",
    "ARM_breakpoint",
    "ARM_cacheflush",
    "ARM_set_tls",
    "ARM_usr26",
    "ARM_usr32",
    "X32_SYSCALL_BIT",
    "_llseek",
    "_newselect",
    "_sysctl",
    "accept",
    "accept4",
    "access",
    "acct",
    "add_key",
    "adjtimex",
    "afs_syscall",
    "alarm",
    "arch_prctl",
    "arch_specific_syscall",
    "arm_fadvise64_64",
    "arm_sync_file_range",
    "bdflush",
    "bind",
    "bpf",
    "break",
    "brk",
    "cacheflush",
    "capget",
    "capset",
    "chdir",
    "chmod",
    "chown",
    "chown32",
    "chroot",
    "clock_adjtime",
    "clock_getres",
    "clock_gettime",
    "clock_nanosleep",
    "clock_settime",
    "clone",
    "clone3",
    "close",
    "connect",
    "copy_file_range",
    "creat",
    "create_module",
    "delete_module",
    "dup",
    "dup2",
    "dup3",
    "epoll_create",
    "epoll_create1",
    "epoll_ctl",
    "epoll_ctl_old",
    "epoll_pwait",
    "epoll_wait",
    "epoll_wait_old",
    "eventfd",
    "eventfd2",
    "execve",
    "execveat",
    "exit",
    "exit_group",
    "faccessat",
    "faccessat2",
    "fadvise64",
    "fadvise64_64",
    "fallocate",
    "fanotify_init",
    "fanotify_mark",
    "fchdir",
    "fchmod",
    "fchmodat",
    "fchmodat2",
    "fchown",
    "fchown32",
    "fchownat",
    "fcntl",
    "fcntl64",
    "fdatasync",
    "fgetxattr",
    "finit_module",
    "flistxattr",
    "flock",
    "fork",
    "fremovexattr",
    "fsconfig",
    "fsetxattr",
    "fsmount",
    "fsopen",
    "fspick",
    "fstat",
    "fstat64",
    "fstatat64",
    "fstatfs",
    "fstatfs64",
    "fsync",
    "ftime",
    "ftruncate",
    "ftruncate64",
    "futex",
    "futimesat",
    "get_kernel_syms",
    "get_mempolicy",
    "get_robust_list",
    "get_thread_area",
    "getcpu",
    "getcwd",
    "getdents",
    "getdents64",
    "getegid",
    "getegid32",
    "geteuid",
    "geteuid32",
    "getgid",
    "getgid32",
    "getgroups",
    "getgroups32",
    "getitimer",
    "getpeername",
    "getpgid",
    "getpgrp",
    "getpid",
    "getpmsg",
    "getppid",
    "getpriority",
    "getrandom",
    "getresgid",
    "getresgid32",
    "getresuid",
    "getresuid32",
    "getrlimit",
    "getrusage",
    "getsid",
    "getsockname",
    "getsockopt",
    "gettid",
    "gettimeofday",
    "getuid",
    "getuid32",
    "getxattr",
    "gtty",
    "idle",
    "init_module",
    "inotify_add_watch",
    "inotify_init",
    "inotify_init1",
    "inotify_rm_watch",
    "io_cancel",
    "io_destroy",
    "io_getevents",
    "io_setup",
    "io_submit",
    "ioctl",
    "ioperm",
    "iopl",
    "ioprio_get",
    "ioprio_set",
    "ipc",
    "kcmp",
    "kexec_file_load",
    "kexec_load",
    "keyctl",
    "kill",
    "lchown",
    "lchown32",
    "lgetxattr",
    "link",
    "linkat",
    "listen",
    "listxattr",
    "llistxattr",
    "lock",
    "lookup_dcookie",
    "lremovexattr",
    "lseek",
    "lsetxattr",
    "lstat",
    "lstat64",
    "madvise",
    "mbind",
    "membarrier",
    "memfd_create",
    "migrate_pages",
    "mincore",
    "mkdir",
    "mkdirat",
    "mknod",
    "mknodat",
    "mlock",
    "mlock2",
    "mlockall",
    "mmap",
    "mmap2",
    "modify_ldt",
    "mount",
    "mount_setattr",
    "move_mount",
    "move_pages",
    "mprotect",
    "mpx",
    "mq_getsetattr",
    "mq_notify",
    "mq_open",
    "mq_timedreceive",
    "mq_timedsend",
    "mq_unlink",
    "mremap",
    "msgctl",
    "msgget",
    "msgrcv",
    "msgsnd",
    "msync",
    "munlock",
    "munlockall",
    "munmap",
    "name_to_handle_at",
    "nanosleep",
    "newfstatat",
    "nfsservctl",
    "nice",
    "oldfstat",
    "oldlstat",
    "oldolduname",
    "oldstat",
    "olduname",
    "open",
    "open_by_handle_at",
    "open_tree",
    "open_tree_attr",
    "openat",
    "openat2",
    "pause",
    "pciconfig_iobase",
    "pciconfig_read",
    "pciconfig_write",
    "perf_event_open",
    "personality",
    "pipe",
    "pipe2",
    "pivot_root",
    "pkey_alloc",
    "pkey_free",
    "pkey_mprotect",
    "poll",
    "ppoll",
    "prctl",
    "pread64",
    "preadv",
    "preadv2",
    "prlimit64",
    "process_vm_readv",
    "process_vm_writev",
    "prof",
    "profil",
    "pselect6",
    "ptrace",
    "putpmsg",
    "pwrite64",
    "pwritev",
    "pwritev2",
    "query_module",
    "quotactl",
    "read",
    "readahead",
    "readdir",
    "readlink",
    "readlinkat",
    "readv",
    "reboot",
    "recv",
    "recvfrom",
    "recvmmsg",
    "recvmmsg_time64",
    "recvmsg",
    "remap_file_pages",
    "removexattr",
    "rename",
    "renameat",
    "renameat2",
    "request_key",
    "restart_syscall",
    "rmdir",
    "rt_sigaction",
    "rt_sigpending",
    "rt_sigprocmask",
    "rt_sigqueueinfo",
    "rt_sigreturn",
    "rt_sigsuspend",
    "rt_sigtimedwait",
    "rt_tgsigqueueinfo",
    "sched_get_priority_max",
    "sched_get_priority_min",
    "sched_getaffinity",
    "sched_getattr",
    "sched_getparam",
    "sched_getscheduler",
    "sched_rr_get_interval",
    "sched_setaffinity",
    "sched_setattr",
    "sched_setparam",
    "sched_setscheduler",
    "sched_yield",
    "seccomp",
    "security",
    "select",
    "semctl",
    "semget",
    "semop",
    "semtimedop",
    "send",
    "sendfile",
    "sendfile64",
    "sendmmsg",
    "sendmsg",
    "sendto",
    "set_mempolicy",
    "set_robust_list",
    "set_thread_area",
    "set_tid_address",
    "setdomainname",
    "setfsgid",
    "setfsgid32",
    "setfsuid",
    "setfsuid32",
    "setgid",
    "setgid32",
    "setgroups",
    "setgroups32",
    "sethostname",
    "setitimer",
    "setns",
    "setpgid",
    "setpriority",
    "setregid",
    "setregid32",
    "setresgid",
    "setresgid32",
    "setresuid",
    "setresuid32",
    "setreuid",
    "setreuid32",
    "setrlimit",
    "setsid",
    "setsockopt",
    "settimeofday",
    "setuid",
    "setuid32",
    "setxattr",
    "sgetmask",
    "shmat",
    "shmctl",
    "shmdt",
    "shmget",
    "shutdown",
    "sigaction",
    "sigaltstack",
    "signal",
    "signalfd",
    "signalfd4",
    "sigpending",
    "sigprocmask",
    "sigreturn",
    "sigsuspend",
    "socket",
    "socketcall",
    "socketpair",
    "splice",
    "ssetmask",
    "stat",
    "stat64",
    "statfs",
    "statfs64",
    "statx",
    "stime",
    "stty",
    "swapoff",
    "swapon",
    "symlink",
    "symlinkat",
    "sync",
    "sync_file_range",
    "sync_file_range2",
    "syncfs",
    "sysfs",
    "sysinfo",
    "syslog",
    "tee",
    "tgkill",
    "time",
    "timer_create",
    "timer_delete",
    "timer_getoverrun",
    "timer_gettime",
    "timer_settime",
    "timerfd_create",
    "timerfd_gettime",
    "timerfd_settime",
    "times",
    "tkill",
    "truncate",
    "truncate64",
    "tuxcall",
    "ugetrlimit",
    "ulimit",
    "umask",
    "umount",
    "umount2",
    "uname",
    "unlink",
    "unlinkat",
    "unshare",
    "uselib",
    "userfaultfd",
    "ustat",
    "utime",
    "utimensat",
    "utimes",
    "vfork",
    "vhangup",
    "vm86",
    "vm86old",
    "vmsplice",
    "vserver",
    "wait4",
    "waitid",
    "waitpid",
    "write",
    "writev",
    "x32_execve",
    "x32_get_robust_list",
    "x32_ioctl",
    "x32_kexec_load",
    "x32_move_pages",
    "x32_mq_notify",
    "x32_preadv",
    "x32_process_vm_readv",
    "x32_process_vm_writev",
    "x32_ptrace",
    "x32_pwritev",
    "x32_readv",
    "x32_recvfrom",
    "x32_recvmmsg",
    "x32_recvmsg",
    "x32_rt_sigaction",
    "x32_rt_sigpending",
    "x32_rt_sigqueueinfo",
    "x32_rt_sigreturn",
    "x32_rt_sigtimedwait",
    "x32_rt_tgsigqueueinfo",
    "x32_sendmmsg",
    "x32_sendmsg",
    "x32_set_robust_list",
    "x32_sigaltstack",
    "x32_timer_create",
    "x32_vmsplice",
    "x32_waitid",
    "x32_writev",
];

pub static SYSNUMS_ARM64: [Sysnum; 468] = {
    let mut table = [Sysnum::Void; 468];
    table[0] = Sysnum::io_setup;
    table[1] = Sysnum::io_destroy;
    table[2] = Sysnum::io_submit;
    table[3] = Sysnum::io_cancel;
    table[4] = Sysnum::io_getevents;
    table[5] = Sysnum::setxattr;
    table[6] = Sysnum::lsetxattr;
    table[7] = Sysnum::fsetxattr;
    table[8] = Sysnum::getxattr;
    table[9] = Sysnum::lgetxattr;
    table[10] = Sysnum::fgetxattr;
    table[11] = Sysnum::listxattr;
    table[12] = Sysnum::llistxattr;
    table[13] = Sysnum::flistxattr;
    table[14] = Sysnum::removexattr;
    table[15] = Sysnum::lremovexattr;
    table[16] = Sysnum::fremovexattr;
    table[17] = Sysnum::getcwd;
    table[18] = Sysnum::lookup_dcookie;
    table[19] = Sysnum::eventfd2;
    table[20] = Sysnum::epoll_create1;
    table[21] = Sysnum::epoll_ctl;
    table[22] = Sysnum::epoll_pwait;
    table[23] = Sysnum::dup;
    table[24] = Sysnum::dup3;
    table[25] = Sysnum::fcntl;
    table[26] = Sysnum::inotify_init1;
    table[27] = Sysnum::inotify_add_watch;
    table[28] = Sysnum::inotify_rm_watch;
    table[29] = Sysnum::ioctl;
    table[30] = Sysnum::ioprio_set;
    table[31] = Sysnum::ioprio_get;
    table[32] = Sysnum::flock;
    table[33] = Sysnum::mknodat;
    table[34] = Sysnum::mkdirat;
    table[35] = Sysnum::unlinkat;
    table[36] = Sysnum::symlinkat;
    table[37] = Sysnum::linkat;
    table[38] = Sysnum::renameat;
    table[39] = Sysnum::umount2;
    table[40] = Sysnum::mount;
    table[41] = Sysnum::pivot_root;
    table[42] = Sysnum::nfsservctl;
    table[43] = Sysnum::statfs;
    table[44] = Sysnum::fstatfs;
    table[45] = Sysnum::truncate;
    table[46] = Sysnum::ftruncate;
    table[47] = Sysnum::fallocate;
    table[48] = Sysnum::faccessat;
    table[49] = Sysnum::chdir;
    table[50] = Sysnum::fchdir;
    table[51] = Sysnum::chroot;
    table[52] = Sysnum::fchmod;
    table[53] = Sysnum::fchmodat;
    table[54] = Sysnum::fchownat;
    table[55] = Sysnum::fchown;
    table[56] = Sysnum::openat;
    table[57] = Sysnum::close;
    table[58] = Sysnum::vhangup;
    table[59] = Sysnum::pipe2;
    table[60] = Sysnum::quotactl;
    table[61] = Sysnum::getdents64;
    table[62] = Sysnum::lseek;
    table[63] = Sysnum::read;
    table[64] = Sysnum::write;
    table[65] = Sysnum::readv;
    table[66] = Sysnum::writev;
    table[67] = Sysnum::pread64;
    table[68] = Sysnum::pwrite64;
    table[69] = Sysnum::preadv;
    table[70] = Sysnum::pwritev;
    table[71] = Sysnum::sendfile;
    table[72] = Sysnum::pselect6;
    table[73] = Sysnum::ppoll;
    table[74] = Sysnum::signalfd4;
    table[75] = Sysnum::vmsplice;
    table[76] = Sysnum::splice;
    table[77] = Sysnum::tee;
    table[78] = Sysnum::readlinkat;
    table[79] = Sysnum::fstatat64;
    table[80] = Sysnum::fstat;
    table[81] = Sysnum::sync;
    table[82] = Sysnum::fsync;
    table[83] = Sysnum::fdatasync;
    table[84] = Sysnum::sync_file_range;
    table[85] = Sysnum::timerfd_create;
    table[86] = Sysnum::timerfd_settime;
    table[87] = Sysnum::timerfd_gettime;
    table[88] = Sysnum::utimensat;
    table[89] = Sysnum::acct;
    table[90] = Sysnum::capget;
    table[91] = Sysnum::capset;
    table[92] = Sysnum::personality;
    table[93] = Sysnum::exit;
    table[94] = Sysnum::exit_group;
    table[95] = Sysnum::waitid;
    table[96] = Sysnum::set_tid_address;
    table[97] = Sysnum::unshare;
    table[98] = Sysnum::futex;
    table[99] = Sysnum::set_robust_list;
    table[100] = Sysnum::get_robust_list;
    table[101] = Sysnum::nanosleep;
    table[102] = Sysnum::getitimer;
    table[103] = Sysnum::setitimer;
    table[104] = Sysnum::kexec_load;
    table[105] = Sysnum::init_module;
    table[106] = Sysnum::delete_module;
    table[107] = Sysnum::timer_create;
    table[108] = Sysnum::timer_gettime;
    table[109] = Sysnum::timer_getoverrun;
    table[110] = Sysnum::timer_settime;
    table[111] = Sysnum::timer_delete;
    table[112] = Sysnum::clock_settime;
    table[113] = Sysnum::clock_gettime;
    table[114] = Sysnum::clock_getres;
    table[115] = Sysnum::clock_nanosleep;
    table[116] = Sysnum::syslog;
    table[117] = Sysnum::ptrace;
    table[118] = Sysnum::sched_setparam;
    table[119] = Sysnum::sched_setscheduler;
    table[120] = Sysnum::sched_getscheduler;
    table[121] = Sysnum::sched_getparam;
    table[122] = Sysnum::sched_setaffinity;
    table[123] = Sysnum::sched_getaffinity;
    table[124] = Sysnum::sched_yield;
    table[125] = Sysnum::sched_get_priority_max;
    table[126] = Sysnum::sched_get_priority_min;
    table[127] = Sysnum::sched_rr_get_interval;
    table[128] = Sysnum::restart_syscall;
    table[129] = Sysnum::kill;
    table[130] = Sysnum::tkill;
    table[131] = Sysnum::tgkill;
    table[132] = Sysnum::sigaltstack;
    table[133] = Sysnum::rt_sigsuspend;
    table[134] = Sysnum::rt_sigaction;
    table[135] = Sysnum::rt_sigprocmask;
    table[136] = Sysnum::rt_sigpending;
    table[137] = Sysnum::rt_sigtimedwait;
    table[138] = Sysnum::rt_sigqueueinfo;
    table[139] = Sysnum::rt_sigreturn;
    table[140] = Sysnum::setpriority;
    table[141] = Sysnum::getpriority;
    table[142] = Sysnum::reboot;
    table[143] = Sysnum::setregid;
    table[144] = Sysnum::setgid;
    table[145] = Sysnum::setreuid;
    table[146] = Sysnum::setuid;
    table[147] = Sysnum::setresuid;
    table[148] = Sysnum::getresuid;
    table[149] = Sysnum::setresgid;
    table[150] = Sysnum::getresgid;
    table[151] = Sysnum::setfsuid;
    table[152] = Sysnum::setfsgid;
    table[153] = Sysnum::times;
    table[154] = Sysnum::setpgid;
    table[155] = Sysnum::getpgid;
    table[156] = Sysnum::getsid;
    table[157] = Sysnum::setsid;
    table[158] = Sysnum::getgroups;
    table[159] = Sysnum::setgroups;
    table[160] = Sysnum::uname;
    table[161] = Sysnum::sethostname;
    table[162] = Sysnum::setdomainname;
    table[163] = Sysnum::getrlimit;
    table[164] = Sysnum::setrlimit;
    table[165] = Sysnum::getrusage;
    table[166] = Sysnum::umask;
    table[167] = Sysnum::prctl;
    table[168] = Sysnum::getcpu;
    table[169] = Sysnum::gettimeofday;
    table[170] = Sysnum::settimeofday;
    table[171] = Sysnum::adjtimex;
    table[172] = Sysnum::getpid;
    table[173] = Sysnum::getppid;
    table[174] = Sysnum::getuid;
    table[175] = Sysnum::geteuid;
    table[176] = Sysnum::getgid;
    table[177] = Sysnum::getegid;
    table[178] = Sysnum::gettid;
    table[179] = Sysnum::sysinfo;
    table[180] = Sysnum::mq_open;
    table[181] = Sysnum::mq_unlink;
    table[182] = Sysnum::mq_timedsend;
    table[183] = Sysnum::mq_timedreceive;
    table[184] = Sysnum::mq_notify;
    table[185] = Sysnum::mq_getsetattr;
    table[186] = Sysnum::msgget;
    table[187] = Sysnum::msgctl;
    table[188] = Sysnum::msgrcv;
    table[189] = Sysnum::msgsnd;
    table[190] = Sysnum::semget;
    table[191] = Sysnum::semctl;
    table[192] = Sysnum::semtimedop;
    table[193] = Sysnum::semop;
    table[194] = Sysnum::shmget;
    table[195] = Sysnum::shmctl;
    table[196] = Sysnum::shmat;
    table[197] = Sysnum::shmdt;
    table[198] = Sysnum::socket;
    table[199] = Sysnum::socketpair;
    table[200] = Sysnum::bind;
    table[201] = Sysnum::listen;
    table[202] = Sysnum::accept;
    table[203] = Sysnum::connect;
    table[204] = Sysnum::getsockname;
    table[205] = Sysnum::getpeername;
    table[206] = Sysnum::sendto;
    table[207] = Sysnum::recvfrom;
    table[208] = Sysnum::setsockopt;
    table[209] = Sysnum::getsockopt;
    table[210] = Sysnum::shutdown;
    table[211] = Sysnum::sendmsg;
    table[212] = Sysnum::recvmsg;
    table[213] = Sysnum::readahead;
    table[214] = Sysnum::brk;
    table[215] = Sysnum::munmap;
    table[216] = Sysnum::mremap;
    table[217] = Sysnum::add_key;
    table[218] = Sysnum::request_key;
    table[219] = Sysnum::keyctl;
    table[220] = Sysnum::clone;
    table[221] = Sysnum::execve;
    table[222] = Sysnum::mmap;
    table[223] = Sysnum::fadvise64;
    table[224] = Sysnum::swapon;
    table[225] = Sysnum::swapoff;
    table[226] = Sysnum::mprotect;
    table[227] = Sysnum::msync;
    table[228] = Sysnum::mlock;
    table[229] = Sysnum::munlock;
    table[230] = Sysnum::mlockall;
    table[231] = Sysnum::munlockall;
    table[232] = Sysnum::mincore;
    table[233] = Sysnum::madvise;
    table[234] = Sysnum::remap_file_pages;
    table[235] = Sysnum::mbind;
    table[236] = Sysnum::get_mempolicy;
    table[237] = Sysnum::set_mempolicy;
    table[238] = Sysnum::migrate_pages;
    table[239] = Sysnum::move_pages;
    table[240] = Sysnum::rt_tgsigqueueinfo;
    table[241] = Sysnum::perf_event_open;
    table[242] = Sysnum::accept4;
    table[243] = Sysnum::recvmmsg;
    table[244] = Sysnum::arch_specific_syscall;
    table[260] = Sysnum::wait4;
    table[261] = Sysnum::prlimit64;
    table[262] = Sysnum::fanotify_init;
    table[263] = Sysnum::fanotify_mark;
    table[264] = Sysnum::name_to_handle_at;
    table[265] = Sysnum::open_by_handle_at;
    table[266] = Sysnum::clock_adjtime;
    table[267] = Sysnum::syncfs;
    table[268] = Sysnum::setns;
    table[269] = Sysnum::sendmmsg;
    table[270] = Sysnum::process_vm_readv;
    table[271] = Sysnum::process_vm_writev;
    table[272] = Sysnum::kcmp;
    table[273] = Sysnum::finit_module;
    table[274] = Sysnum::sched_setattr;
    table[275] = Sysnum::sched_getattr;
    table[276] = Sysnum::renameat2;
    table[277] = Sysnum::seccomp;
    table[278] = Sysnum::getrandom;
    table[279] = Sysnum::memfd_create;
    table[280] = Sysnum::bpf;
    table[281] = Sysnum::execveat;
    table[282] = Sysnum::userfaultfd;
    table[283] = Sysnum::membarrier;
    table[284] = Sysnum::mlock2;
    table[285] = Sysnum::copy_file_range;
    table[286] = Sysnum::preadv2;
    table[287] = Sysnum::pwritev2;
    table[288] = Sysnum::pkey_mprotect;
    table[289] = Sysnum::pkey_alloc;
    table[290] = Sysnum::pkey_free;
    table[291] = Sysnum::statx;
    table[428] = Sysnum::open_tree;
    table[429] = Sysnum::move_mount;
    table[430] = Sysnum::fsopen;
    table[431] = Sysnum::fsconfig;
    table[432] = Sysnum::fsmount;
    table[433] = Sysnum::fspick;
    table[435] = Sysnum::clone3;
    table[437] = Sysnum::openat2;
    table[439] = Sysnum::faccessat2;
    table[442] = Sysnum::mount_setattr;
    table[452] = Sysnum::fchmodat2;
    table[467] = Sysnum::open_tree_attr;
    table
};

pub static SYSNUMS_ARM: [Sysnum; 468] = {
    let mut table = [Sysnum::Void; 468];
    table[0] = Sysnum::restart_syscall;
    table[1] = Sysnum::exit;
    table[2] = Sysnum::fork;
    table[3] = Sysnum::read;
    table[4] = Sysnum::write;
    table[5] = Sysnum::open;
    table[6] = Sysnum::close;
    table[8] = Sysnum::creat;
    table[9] = Sysnum::link;
    table[10] = Sysnum::unlink;
    table[11] = Sysnum::execve;
    table[12] = Sysnum::chdir;
    table[14] = Sysnum::mknod;
    table[15] = Sysnum::chmod;
    table[16] = Sysnum::lchown;
    table[19] = Sysnum::lseek;
    table[20] = Sysnum::getpid;
    table[21] = Sysnum::mount;
    table[23] = Sysnum::setuid;
    table[24] = Sysnum::getuid;
    table[26] = Sysnum::ptrace;
    table[29] = Sysnum::pause;
    table[30] = Sysnum::utime;
    table[33] = Sysnum::access;
    table[34] = Sysnum::nice;
    table[36] = Sysnum::sync;
    table[37] = Sysnum::kill;
    table[38] = Sysnum::rename;
    table[39] = Sysnum::mkdir;
    table[40] = Sysnum::rmdir;
    table[41] = Sysnum::dup;
    table[42] = Sysnum::pipe;
    table[43] = Sysnum::times;
    table[45] = Sysnum::brk;
    table[46] = Sysnum::setgid;
    table[47] = Sysnum::getgid;
    table[49] = Sysnum::geteuid;
    table[50] = Sysnum::getegid;
    table[51] = Sysnum::acct;
    table[52] = Sysnum::umount2;
    table[54] = Sysnum::ioctl;
    table[55] = Sysnum::fcntl;
    table[57] = Sysnum::setpgid;
    table[60] = Sysnum::umask;
    table[61] = Sysnum::chroot;
    table[62] = Sysnum::ustat;
    table[63] = Sysnum::dup2;
    table[64] = Sysnum::getppid;
    table[65] = Sysnum::getpgrp;
    table[66] = Sysnum::setsid;
    table[67] = Sysnum::sigaction;
    table[70] = Sysnum::setreuid;
    table[71] = Sysnum::setregid;
    table[72] = Sysnum::sigsuspend;
    table[73] = Sysnum::sigpending;
    table[74] = Sysnum::sethostname;
    table[75] = Sysnum::setrlimit;
    table[77] = Sysnum::getrusage;
    table[78] = Sysnum::gettimeofday;
    table[79] = Sysnum::settimeofday;
    table[80] = Sysnum::getgroups;
    table[81] = Sysnum::setgroups;
    table[83] = Sysnum::symlink;
    table[85] = Sysnum::readlink;
    table[86] = Sysnum::uselib;
    table[87] = Sysnum::swapon;
    table[88] = Sysnum::reboot;
    table[91] = Sysnum::munmap;
    table[92] = Sysnum::truncate;
    table[93] = Sysnum::ftruncate;
    table[94] = Sysnum::fchmod;
    table[95] = Sysnum::fchown;
    table[96] = Sysnum::getpriority;
    table[97] = Sysnum::setpriority;
    table[99] = Sysnum::statfs;
    table[100] = Sysnum::fstatfs;
    table[103] = Sysnum::syslog;
    table[104] = Sysnum::setitimer;
    table[105] = Sysnum::getitimer;
    table[106] = Sysnum::stat;
    table[107] = Sysnum::lstat;
    table[108] = Sysnum::fstat;
    table[111] = Sysnum::vhangup;
    table[114] = Sysnum::wait4;
    table[115] = Sysnum::swapoff;
    table[116] = Sysnum::sysinfo;
    table[118] = Sysnum::fsync;
    table[119] = Sysnum::sigreturn;
    table[120] = Sysnum::clone;
    table[121] = Sysnum::setdomainname;
    table[122] = Sysnum::uname;
    table[124] = Sysnum::adjtimex;
    table[125] = Sysnum::mprotect;
    table[126] = Sysnum::sigprocmask;
    table[128] = Sysnum::init_module;
    table[129] = Sysnum::delete_module;
    table[131] = Sysnum::quotactl;
    table[132] = Sysnum::getpgid;
    table[133] = Sysnum::fchdir;
    table[134] = Sysnum::bdflush;
    table[135] = Sysnum::sysfs;
    table[136] = Sysnum::personality;
    table[138] = Sysnum::setfsuid;
    table[139] = Sysnum::setfsgid;
    table[140] = Sysnum::_llseek;
    table[141] = Sysnum::getdents;
    table[142] = Sysnum::_newselect;
    table[143] = Sysnum::flock;
    table[144] = Sysnum::msync;
    table[145] = Sysnum::readv;
    table[146] = Sysnum::writev;
    table[147] = Sysnum::getsid;
    table[148] = Sysnum::fdatasync;
    table[149] = Sysnum::_sysctl;
    table[150] = Sysnum::mlock;
    table[151] = Sysnum::munlock;
    table[152] = Sysnum::mlockall;
    table[153] = Sysnum::munlockall;
    table[154] = Sysnum::sched_setparam;
    table[155] = Sysnum::sched_getparam;
    table[156] = Sysnum::sched_setscheduler;
    table[157] = Sysnum::sched_getscheduler;
    table[158] = Sysnum::sched_yield;
    table[159] = Sysnum::sched_get_priority_max;
    table[160] = Sysnum::sched_get_priority_min;
    table[161] = Sysnum::sched_rr_get_interval;
    table[162] = Sysnum::nanosleep;
    table[163] = Sysnum::mremap;
    table[164] = Sysnum::setresuid;
    table[165] = Sysnum::getresuid;
    table[168] = Sysnum::poll;
    table[169] = Sysnum::nfsservctl;
    table[170] = Sysnum::setresgid;
    table[171] = Sysnum::getresgid;
    table[172] = Sysnum::prctl;
    table[173] = Sysnum::rt_sigreturn;
    table[174] = Sysnum::rt_sigaction;
    table[175] = Sysnum::rt_sigprocmask;
    table[176] = Sysnum::rt_sigpending;
    table[177] = Sysnum::rt_sigtimedwait;
    table[178] = Sysnum::rt_sigqueueinfo;
    table[179] = Sysnum::rt_sigsuspend;
    table[180] = Sysnum::pread64;
    table[181] = Sysnum::pwrite64;
    table[182] = Sysnum::chown;
    table[183] = Sysnum::getcwd;
    table[184] = Sysnum::capget;
    table[185] = Sysnum::capset;
    table[186] = Sysnum::sigaltstack;
    table[187] = Sysnum::sendfile;
    table[190] = Sysnum::vfork;
    table[191] = Sysnum::ugetrlimit;
    table[192] = Sysnum::mmap2;
    table[193] = Sysnum::truncate64;
    table[194] = Sysnum::ftruncate64;
    table[195] = Sysnum::stat64;
    table[196] = Sysnum::lstat64;
    table[197] = Sysnum::fstat64;
    table[198] = Sysnum::lchown32;
    table[199] = Sysnum::getuid32;
    table[200] = Sysnum::getgid32;
    table[201] = Sysnum::geteuid32;
    table[202] = Sysnum::getegid32;
    table[203] = Sysnum::setreuid32;
    table[204] = Sysnum::setregid32;
    table[205] = Sysnum::getgroups32;
    table[206] = Sysnum::setgroups32;
    table[207] = Sysnum::fchown32;
    table[208] = Sysnum::setresuid32;
    table[209] = Sysnum::getresuid32;
    table[210] = Sysnum::setresgid32;
    table[211] = Sysnum::getresgid32;
    table[212] = Sysnum::chown32;
    table[213] = Sysnum::setuid32;
    table[214] = Sysnum::setgid32;
    table[215] = Sysnum::setfsuid32;
    table[216] = Sysnum::setfsgid32;
    table[217] = Sysnum::getdents64;
    table[218] = Sysnum::pivot_root;
    table[219] = Sysnum::mincore;
    table[220] = Sysnum::madvise;
    table[221] = Sysnum::fcntl64;
    table[224] = Sysnum::gettid;
    table[225] = Sysnum::readahead;
    table[226] = Sysnum::setxattr;
    table[227] = Sysnum::lsetxattr;
    table[228] = Sysnum::fsetxattr;
    table[229] = Sysnum::getxattr;
    table[230] = Sysnum::lgetxattr;
    table[231] = Sysnum::fgetxattr;
    table[232] = Sysnum::listxattr;
    table[233] = Sysnum::llistxattr;
    table[234] = Sysnum::flistxattr;
    table[235] = Sysnum::removexattr;
    table[236] = Sysnum::lremovexattr;
    table[237] = Sysnum::fremovexattr;
    table[238] = Sysnum::tkill;
    table[239] = Sysnum::sendfile64;
    table[240] = Sysnum::futex;
    table[241] = Sysnum::sched_setaffinity;
    table[242] = Sysnum::sched_getaffinity;
    table[243] = Sysnum::io_setup;
    table[244] = Sysnum::io_destroy;
    table[245] = Sysnum::io_getevents;
    table[246] = Sysnum::io_submit;
    table[247] = Sysnum::io_cancel;
    table[248] = Sysnum::exit_group;
    table[249] = Sysnum::lookup_dcookie;
    table[250] = Sysnum::epoll_create;
    table[251] = Sysnum::epoll_ctl;
    table[252] = Sysnum::epoll_wait;
    table[253] = Sysnum::remap_file_pages;
    table[256] = Sysnum::set_tid_address;
    table[257] = Sysnum::timer_create;
    table[258] = Sysnum::timer_settime;
    table[259] = Sysnum::timer_gettime;
    table[260] = Sysnum::timer_getoverrun;
    table[261] = Sysnum::timer_delete;
    table[262] = Sysnum::clock_settime;
    table[263] = Sysnum::clock_gettime;
    table[264] = Sysnum::clock_getres;
    table[265] = Sysnum::clock_nanosleep;
    table[266] = Sysnum::statfs64;
    table[267] = Sysnum::fstatfs64;
    table[268] = Sysnum::tgkill;
    table[269] = Sysnum::utimes;
    table[270] = Sysnum::arm_fadvise64_64;
    table[271] = Sysnum::pciconfig_iobase;
    table[272] = Sysnum::pciconfig_read;
    table[273] = Sysnum::pciconfig_write;
    table[274] = Sysnum::mq_open;
    table[275] = Sysnum::mq_unlink;
    table[276] = Sysnum::mq_timedsend;
    table[277] = Sysnum::mq_timedreceive;
    table[278] = Sysnum::mq_notify;
    table[279] = Sysnum::mq_getsetattr;
    table[280] = Sysnum::waitid;
    table[281] = Sysnum::socket;
    table[282] = Sysnum::bind;
    table[283] = Sysnum::connect;
    table[284] = Sysnum::listen;
    table[285] = Sysnum::accept;
    table[286] = Sysnum::getsockname;
    table[287] = Sysnum::getpeername;
    table[288] = Sysnum::socketpair;
    table[289] = Sysnum::send;
    table[290] = Sysnum::sendto;
    table[291] = Sysnum::recv;
    table[292] = Sysnum::recvfrom;
    table[293] = Sysnum::shutdown;
    table[294] = Sysnum::setsockopt;
    table[295] = Sysnum::getsockopt;
    table[296] = Sysnum::sendmsg;
    table[297] = Sysnum::recvmsg;
    table[298] = Sysnum::semop;
    table[299] = Sysnum::semget;
    table[300] = Sysnum::semctl;
    table[301] = Sysnum::msgsnd;
    table[302] = Sysnum::msgrcv;
    table[303] = Sysnum::msgget;
    table[304] = Sysnum::msgctl;
    table[305] = Sysnum::shmat;
    table[306] = Sysnum::shmdt;
    table[307] = Sysnum::shmget;
    table[308] = Sysnum::shmctl;
    table[309] = Sysnum::add_key;
    table[310] = Sysnum::request_key;
    table[311] = Sysnum::keyctl;
    table[312] = Sysnum::semtimedop;
    table[313] = Sysnum::vserver;
    table[314] = Sysnum::ioprio_set;
    table[315] = Sysnum::ioprio_get;
    table[316] = Sysnum::inotify_init;
    table[317] = Sysnum::inotify_add_watch;
    table[318] = Sysnum::inotify_rm_watch;
    table[319] = Sysnum::mbind;
    table[320] = Sysnum::get_mempolicy;
    table[321] = Sysnum::set_mempolicy;
    table[322] = Sysnum::openat;
    table[323] = Sysnum::mkdirat;
    table[324] = Sysnum::mknodat;
    table[325] = Sysnum::fchownat;
    table[326] = Sysnum::futimesat;
    table[327] = Sysnum::fstatat64;
    table[328] = Sysnum::unlinkat;
    table[329] = Sysnum::renameat;
    table[330] = Sysnum::linkat;
    table[331] = Sysnum::symlinkat;
    table[332] = Sysnum::readlinkat;
    table[333] = Sysnum::fchmodat;
    table[334] = Sysnum::faccessat;
    table[335] = Sysnum::pselect6;
    table[336] = Sysnum::ppoll;
    table[337] = Sysnum::unshare;
    table[338] = Sysnum::set_robust_list;
    table[339] = Sysnum::get_robust_list;
    table[340] = Sysnum::splice;
    table[341] = Sysnum::arm_sync_file_range;
    table[342] = Sysnum::tee;
    table[343] = Sysnum::vmsplice;
    table[344] = Sysnum::move_pages;
    table[345] = Sysnum::getcpu;
    table[346] = Sysnum::epoll_pwait;
    table[347] = Sysnum::kexec_load;
    table[348] = Sysnum::utimensat;
    table[349] = Sysnum::signalfd;
    table[350] = Sysnum::timerfd_create;
    table[351] = Sysnum::eventfd;
    table[352] = Sysnum::fallocate;
    table[353] = Sysnum::timerfd_settime;
    table[354] = Sysnum::timerfd_gettime;
    table[355] = Sysnum::signalfd4;
    table[356] = Sysnum::eventfd2;
    table[357] = Sysnum::epoll_create1;
    table[358] = Sysnum::dup3;
    table[359] = Sysnum::pipe2;
    table[360] = Sysnum::inotify_init1;
    table[361] = Sysnum::preadv;
    table[362] = Sysnum::pwritev;
    table[363] = Sysnum::rt_tgsigqueueinfo;
    table[364] = Sysnum::perf_event_open;
    table[365] = Sysnum::recvmmsg;
    table[366] = Sysnum::accept4;
    table[367] = Sysnum::fanotify_init;
    table[368] = Sysnum::fanotify_mark;
    table[369] = Sysnum::prlimit64;
    table[370] = Sysnum::name_to_handle_at;
    table[371] = Sysnum::open_by_handle_at;
    table[372] = Sysnum::clock_adjtime;
    table[373] = Sysnum::syncfs;
    table[374] = Sysnum::sendmmsg;
    table[375] = Sysnum::setns;
    table[376] = Sysnum::process_vm_readv;
    table[377] = Sysnum::process_vm_writev;
    table[378] = Sysnum::kcmp;
    table[379] = Sysnum::finit_module;
    table[380] = Sysnum::sched_setattr;
    table[381] = Sysnum::sched_getattr;
    table[382] = Sysnum::renameat2;
    table[383] = Sysnum::seccomp;
    table[384] = Sysnum::getrandom;
    table[385] = Sysnum::memfd_create;
    table[386] = Sysnum::bpf;
    table[387] = Sysnum::execveat;
    table[388] = Sysnum::userfaultfd;
    table[389] = Sysnum::membarrier;
    table[390] = Sysnum::mlock2;
    table[391] = Sysnum::copy_file_range;
    table[392] = Sysnum::preadv2;
    table[393] = Sysnum::pwritev2;
    table[394] = Sysnum::pkey_mprotect;
    table[395] = Sysnum::pkey_alloc;
    table[396] = Sysnum::pkey_free;
    table[397] = Sysnum::statx;
    table[417] = Sysnum::recvmmsg_time64;
    table[428] = Sysnum::open_tree;
    table[429] = Sysnum::move_mount;
    table[430] = Sysnum::fsopen;
    table[431] = Sysnum::fsconfig;
    table[432] = Sysnum::fsmount;
    table[433] = Sysnum::fspick;
    table[435] = Sysnum::clone3;
    table[437] = Sysnum::openat2;
    table[439] = Sysnum::faccessat2;
    table[442] = Sysnum::mount_setattr;
    table[452] = Sysnum::fchmodat2;
    table[467] = Sysnum::open_tree_attr;
    table
};

