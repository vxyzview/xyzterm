/*
 * In-process ELF loader used by the no-ptrace (seccomp RET_TRAP) mode.
 *
 * Once the initial guest image is mapped, the engine process *is* the guest.
 * Subsequent execve calls build the new image on top of the same process and
 * jump to its entry point, so no ptrace stops or kernel exec are involved.
 */
#include "xyzroot.h"
#include "arch.h"

#include <dirent.h>
#include <elf.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/stat.h>
#include <time.h>

char xyz_self_exe_host[XYZ_PATH_MAX];
char xyz_self_exe_guest[XYZ_PATH_MAX];

#if defined(__x86_64__) || defined(__aarch64__) || defined(__arm__)

#define XYZ_MAX_PHDRS 256
#define XYZ_MAX_MAPS 512
#define XYZ_MAX_AUXV 96
#define XYZ_MAX_ARGS 1024
#define XYZ_GUEST_STACK (8UL * 1024UL * 1024UL)

#if defined(__arm__)
typedef Elf32_Ehdr xyz_ehdr_t;
typedef Elf32_Phdr xyz_phdr_t;
#define XYZ_ELFCLASS ELFCLASS32
#else
typedef Elf64_Ehdr xyz_ehdr_t;
typedef Elf64_Phdr xyz_phdr_t;
#define XYZ_ELFCLASS ELFCLASS64
#endif

struct elf_loaded {
	unsigned long bias;
	unsigned long entry;
	unsigned long phdr;
	unsigned short phent;
	unsigned short phnum;
	unsigned long map_start;
	unsigned long map_end;
};

struct img_identity {
	dev_t dev;
	ino_t ino;
	off_t size;
	struct timespec mtime;
	struct timespec ctime;
};

struct map_range {
	unsigned long start;
	unsigned long end;
};

static size_t g_page_size;
static int g_aux_captured;
static struct {
	unsigned long type;
	unsigned long val;
} g_auxv[XYZ_MAX_AUXV];
static int g_auxc;

static int g_engine_maps_captured;
static struct map_range g_engine_maps[XYZ_MAX_MAPS];
static int g_engine_map_count;

struct parsed_elf {
	xyz_ehdr_t eh;
	int phnum;
	xyz_phdr_t phdrs[XYZ_MAX_PHDRS];
	int has_interp_path;
	char interp_name[XYZ_PATH_MAX];
	unsigned long low;
	unsigned long high;
};

static unsigned long g_old_main_start;
static unsigned long g_old_main_end;
static unsigned long g_old_interp_start;
static unsigned long g_old_interp_end;
static int g_img_valid;
static struct img_identity g_img_id;
static struct parsed_elf g_cached_elf;
static struct elf_loaded g_cached_loaded;
static unsigned long g_guest_stacks[2];
static int g_guest_stack_cur = -1;
static pid_t g_loader_pid;

static char g_chain_interp[4][XYZ_PATH_MAX];
static char g_chain_arg[4][XYZ_PATH_MAX];
static char g_chain_host[4][XYZ_PATH_MAX];

static size_t page_size(void)
{
	if (!g_page_size) {
		long p = sysconf(_SC_PAGESIZE);
		g_page_size = (p > 0) ? (size_t)p : 4096;
	}
	return g_page_size;
}

static unsigned long align_down(unsigned long v, unsigned long a)
{
	return v & ~(a - 1);
}

static unsigned long align_up(unsigned long v, unsigned long a)
{
	return (v + a - 1) & ~(a - 1);
}

struct cloexec_dirent64 {
	uint64_t d_ino;
	int64_t d_off;
	unsigned short d_reclen;
	unsigned char d_type;
	char d_name[];
} __attribute__((packed));

static void close_cloexec_fds(void)
{
	int self_fd = (int)xyz_raw_syscall(SYS_openat, AT_FDCWD,
					    (long)"/proc/self/fd",
					    O_RDONLY | O_DIRECTORY | O_CLOEXEC,
					    0, 0, 0);
	if (self_fd < 0)
		return;
	char buf[4096] = { 0 };
	for (;;) {
		long r = xyz_raw_syscall(SYS_getdents64, self_fd,
					  (long)buf, sizeof(buf),
					  0, 0, 0);
		if (r <= 0)
			break;
		for (long off = 0; off < r;) {
			struct cloexec_dirent64 *de =
				(struct cloexec_dirent64 *)(buf + off);
			if (de->d_reclen == 0)
				break;
			const char *name = de->d_name;
			const char *name_end =
				(const char *)de + de->d_reclen;
			if (name < name_end && name[0] >= '0' &&
			    name[0] <= '9') {
				long fd = 0;
				const char *q = name;
				while (q < name_end && *q >= '0' && *q <= '9')
					fd = fd * 10 + (*q++ - '0');
				if (q < name_end && *q == '\0' && fd > 0 &&
				    fd != self_fd && fd <= INT_MAX) {
					long flags = xyz_raw_syscall(
						SYS_fcntl, fd, F_GETFD,
						0, 0, 0, 0);
					if (flags >= 0 &&
					    (flags & FD_CLOEXEC))
						(void)xyz_raw_syscall(
							SYS_close, fd,
							0, 0, 0, 0, 0);
				}
			}
			off += de->d_reclen;
		}
	}
	(void)xyz_raw_syscall(SYS_close, self_fd, 0, 0, 0, 0, 0);
}

static int pread_all(int fd, void *buf, size_t len, off_t off)
{
	unsigned char *p = buf;
	size_t done = 0;
	while (done < len) {
		ssize_t n = pread(fd, p + done, len - done,
				   off + (off_t)done);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			return -errno;
		}
		if (n == 0)
			return -EIO;
		done += (size_t)n;
	}
	return 0;
}

static void capture_auxv(void)
{
	if (g_aux_captured)
		return;
	g_aux_captured = 1;
	int fd = open("/proc/self/auxv", O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return;
	unsigned long pairs[XYZ_MAX_AUXV * 2];
	ssize_t n = read(fd, pairs, sizeof(pairs));
	close(fd);
	if (n <= 0)
		return;
	size_t count = (size_t)n / (sizeof(unsigned long) * 2);
	for (size_t i = 0; i + 1 < count; i++) {
		unsigned long type = pairs[i * 2];
		unsigned long val = pairs[i * 2 + 1];
		if (type == AT_NULL)
			break;
		if (g_auxc < XYZ_MAX_AUXV) {
			g_auxv[g_auxc].type = type;
			g_auxv[g_auxc].val = val;
			g_auxc++;
		}
	}
}

static void capture_engine_maps(void)
{
	if (g_engine_maps_captured)
		return;
	g_engine_maps_captured = 1;
	FILE *f = fopen("/proc/self/maps", "r");
	if (!f)
		return;
	char line[1024];
	while (fgets(line, sizeof(line), f) && g_engine_map_count < XYZ_MAX_MAPS) {
		unsigned long start = 0, end = 0;
		char perms[8];
		if (sscanf(line, "%lx-%lx %7s", &start, &end, perms) != 3)
			continue;
		if (end <= start)
			continue;
		g_engine_maps[g_engine_map_count].start = start;
		g_engine_maps[g_engine_map_count].end = end;
		g_engine_map_count++;
	}
	fclose(f);
}

static int overlaps_engine(unsigned long start, unsigned long end)
{
	for (int i = 0; i < g_engine_map_count; i++) {
		if (start < g_engine_maps[i].end &&
		    end > g_engine_maps[i].start)
			return 1;
	}
	return 0;
}

static void unmap_range(unsigned long start, unsigned long end)
{
	if (end > start)
		munmap((void *)start, end - start);
}

static void unmap_excluding(unsigned long start, unsigned long end,
			     unsigned long k1s, unsigned long k1e,
			     unsigned long k2s, unsigned long k2e)
{
	if (end <= start)
		return;
	if (k1e <= k1s)
		k1s = k1e = 0;
	if (k2e <= k2s)
		k2s = k2e = 0;
	if (k2s && (!k1s || k2s < k1s)) {
		unsigned long ts = k1s, te = k1e;
		k1s = k2s; k1e = k2e;
		k2s = ts; k2e = te;
	}
	unsigned long cur = start;
	unsigned long keeps[2][2] = {
		{ k1s, k1e }, { k2s, k2e }
	};
	for (int i = 0; i < 2; i++) {
		unsigned long ks = keeps[i][0], ke = keeps[i][1];
		if (ke <= cur || ks >= end)
			continue;
		if (ks > cur)
			unmap_range(cur, ks < end ?
ks : end);
		if (ke > cur)
			cur = ke;
	}
	if (cur < end)
		unmap_range(cur, end);
}

static int same_img_identity(const struct stat *sb)
{
	if (!g_img_valid)
		return 0;
	return g_img_id.dev == sb->st_dev &&
	       g_img_id.ino == sb->st_ino &&
	       g_img_id.size == sb->st_size &&
	       g_img_id.mtime.tv_sec == sb->st_mtim.tv_sec &&
	       g_img_id.mtime.tv_nsec == sb->st_mtim.tv_nsec &&
	       g_img_id.ctime.tv_sec == sb->st_ctim.tv_sec &&
	       g_img_id.ctime.tv_nsec == sb->st_ctim.tv_nsec;
}

static void save_img_identity(const struct stat *sb)
{
	g_img_id.dev = sb->st_dev;
	g_img_id.ino = sb->st_ino;
	g_img_id.size = sb->st_size;
	g_img_id.mtime = sb->st_mtim;
	g_img_id.ctime = sb->st_ctim;
	g_img_valid = 1;
}

static int guest_cwd_now(char *out, size_t cap)
{
	char host[XYZ_PATH_MAX];
	ssize_t n = readlink("/proc/self/cwd", host, sizeof(host) - 1);
	if (n <= 0)
		return -1;
	host[n] = '\0';
	if (xyz_map_host_to_guest(host, out, cap) != 0)
		return -1;
	return 0;
}

static int resolve_in_guest(const char *path, char *host_out, size_t host_cap)
{
	char cwd[XYZ_PATH_MAX];
	if (path[0] == '/') {
		strcpy(cwd, "/");
	} else if (guest_cwd_now(cwd, sizeof(cwd)) != 0) {
		strcpy(cwd, "/");
	}
	struct xyz_resolved res;
	int rr = xyz_resolve(cwd, path, 1, &res);
	if (rr < 0)
		return rr;
	if (strlen(res.host) + 1 > host_cap)
		return -ENAMETOOLONG;
	strcpy(host_out, res.host);
	return 0;
}

static int elf_load_range_valid(const xyz_phdr_t *ph, unsigned long page)
{
	if (ph->p_filesz > ph->p_memsz)
		return 0;
	if (ph->p_vaddr > ULONG_MAX - ph->p_memsz)
		return 0;
	unsigned long end = ph->p_vaddr + ph->p_memsz;
	if (end > ULONG_MAX - (page - 1))
		return 0;
	if (ph->p_filesz > 0 &&
	    (ph->p_vaddr & (page - 1)) != (ph->p_offset & (page - 1)))
		return 0;
	return 1;
}

static int parse_elf(int fd, struct parsed_elf *pe)
{
	xyz_ehdr_t eh;
	if (pread_all(fd, &eh, sizeof(eh), 0) < 0)
		return -ENOEXEC;
	if (memcmp(eh.e_ident, ELFMAG, SELFMAG) != 0 ||
	    eh.e_ident[EI_CLASS] != XYZ_ELFCLASS ||
	    eh.e_phentsize != sizeof(xyz_phdr_t) ||
	    eh.e_phnum == 0 || eh.e_phnum > XYZ_MAX_PHDRS ||
	    (eh.e_type != ET_EXEC && eh.e_type != ET_DYN))
		return -ENOEXEC;
#if defined(__x86_64__)
	if (eh.e_machine != EM_X86_64)
		return -ENOEXEC;
#elif defined(__aarch64__)
	if (eh.e_machine != EM_AARCH64)
		return -ENOEXEC;
#elif defined(__arm__)
	if (eh.e_machine != EM_ARM)
		return -ENOEXEC;
#endif
	pe->eh = eh;
	pe->phnum = eh.e_phnum;
	pe->has_interp_path = 0;
	pe->interp_name[0] = '\0';
	if (pread_all(fd, pe->phdrs,
		       (size_t)eh.e_phnum * sizeof(xyz_phdr_t),
		       (off_t)eh.e_phoff) < 0)
		return -ENOEXEC;

	unsigned long page = page_size();
	unsigned long low = ~0UL, high = 0;
	for (int i = 0; i < pe->phnum; i++) {
		xyz_phdr_t *ph = &pe->phdrs[i];
		if (ph->p_type != PT_LOAD || ph->p_memsz == 0)
			continue;
		if (!elf_load_range_valid(ph, page))
			return -ENOEXEC;
		unsigned long st = align_down(ph->p_vaddr, page);
		unsigned long en = align_up(ph->p_vaddr + ph->p_memsz, page);
		if (st < low)
			low = st;
		if (en > high)
			high = en;
	}
	if (low >= high)
		return -ENOEXEC;
	pe->low = low;
	pe->high = high;

	for (int i = 0; i < pe->phnum; i++) {
		xyz_phdr_t *ph = &pe->phdrs[i];
		if (ph->p_type != PT_INTERP || ph->p_filesz == 0)
			continue;
		size_t n = ph->p_filesz;
		if (n >= sizeof(pe->interp_name))
			n = sizeof(pe->interp_name) - 1;
		if (pread_all(fd, pe->interp_name, n, (off_t)ph->p_offset) < 0)
			return -ENOEXEC;
		pe->interp_name[n] = '\0';
		pe->has_interp_path = 1;
		break;
	}
	return 0;
}

static int map_elf(int fd, const struct parsed_elf *pe, struct elf_loaded *out)
{
	const xyz_ehdr_t *ehp = &pe->eh;
	if (memcmp(ehp->e_ident, ELFMAG, SELFMAG) != 0 ||
	    ehp->e_ident[EI_CLASS] != XYZ_ELFCLASS ||
	    ehp->e_phentsize != sizeof(xyz_phdr_t) ||
	    (ehp->e_type != ET_EXEC && ehp->e_type != ET_DYN))
		return -ENOEXEC;

	unsigned long page = page_size();
	unsigned long min_vaddr = pe->low;
	unsigned long max_vaddr = pe->high;
	unsigned long bias = 0;
	unsigned long track_start = min_vaddr;
	unsigned long track_end = max_vaddr;
	if (ehp->e_type == ET_EXEC) {
		if (overlaps_engine(min_vaddr, max_vaddr))
			return -EEXIST;
	} else {
		unsigned long span = max_vaddr - min_vaddr;
		void *reserve = mmap(NULL, span, PROT_NONE,
				      MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
		if (reserve == MAP_FAILED)
			return -errno;
		bias = (unsigned long)reserve - min_vaddr;
		track_start = (unsigned long)reserve;
		track_end = (unsigned long)reserve + span;
	}

	for (int i = 0; i < pe->phnum; i++) {
		const xyz_phdr_t *p = &pe->phdrs[i];
		if (p->p_type != PT_LOAD || p->p_memsz == 0)
			continue;
		if (!elf_load_range_valid(p, page))
			return -ENOEXEC;
		int prot = 0;
		if (p->p_flags & PF_R)
			prot |= PROT_READ;
		if (p->p_flags & PF_W)
			prot |= PROT_WRITE;
		if (p->p_flags & PF_X)
			prot |= PROT_EXEC;

		unsigned long vpage = align_down(p->p_vaddr, page);
		unsigned long mem_end = align_up(p->p_vaddr + p->p_memsz, page);
		unsigned long file_end = p->p_vaddr + p->p_filesz;

		/*
		 * Read-only/executable segments are mapped with their final
		 * protections directly.  Mapping them writable first and then
		 * calling mprotect(PROT_EXEC) is rejected by Android SELinux
		 * (execmod) for app/shell data files, while a direct
		 * PROT_READ|PROT_EXEC mmap (what the dynamic linker does) is
		 * allowed and also saves a syscall.
		 */
		int need_write = (prot & PROT_WRITE) != 0;
		int need_zero_tail = p->p_memsz > p->p_filesz &&
			file_end < align_up(file_end, page);
		int map_prot = (need_write || need_zero_tail) ?
			(PROT_READ | PROT_WRITE) : prot;
		if (p->p_filesz > 0) {
			unsigned long file_map_end = align_up(file_end, page);
			unsigned long file_off = align_down(p->p_offset, page);
			void *m = mmap((void *)(bias + vpage),
					file_map_end - vpage,
					map_prot,
					MAP_PRIVATE | MAP_FIXED | MAP_NORESERVE,
					fd, (off_t)file_off);
			if (m == MAP_FAILED) {
				XYZ_DBG("map_elf: file mmap vaddr=%lx len=%lx prot=%x failed errno=%d",
					 bias + vpage,
					 file_map_end - vpage, prot,
					 errno);
				return -errno;
			}
			/*
			 * Like the kernel's padzero(): everything after
			 * p_filesz in the last file-backed page must be
			 * zero, including the bytes between p_memsz and
			 * the page boundary.  ld.so's minimal allocator
			 * starts allocating right after its BSS _end.
			 */
			if ((need_write || need_zero_tail) &&
			    file_map_end > file_end)
				memset((void *)(bias + file_end), 0,
				       file_map_end - file_end);
			if (p->p_memsz > p->p_filesz) {
				unsigned long zero_end =
					p->p_vaddr + p->p_memsz;
				unsigned long anon_start = file_map_end;
				unsigned long anon_end =
					align_up(zero_end, page);
				if (anon_start < anon_end) {
					void *a = mmap(
						(void *)(bias + anon_start),
						anon_end - anon_start,
						map_prot,
						MAP_PRIVATE |
						MAP_ANONYMOUS |
						MAP_FIXED | MAP_NORESERVE,
						-1, 0);
					if (a == MAP_FAILED)
						return -errno;
				}
			}
			if (prot != map_prot &&
			    mprotect((void *)(bias + vpage),
				     mem_end - vpage, prot) != 0) {
				XYZ_DBG("map_elf: mprotect addr=%lx len=%lx prot=%x failed errno=%d",
					 bias + vpage, mem_end - vpage,
					 prot, errno);
				return -errno;
			}
		} else {
			void *a = mmap((void *)(bias + vpage),
					mem_end - vpage,
					map_prot,
					MAP_PRIVATE | MAP_ANONYMOUS |
					MAP_FIXED | MAP_NORESERVE,
					-1, 0);
			if (a == MAP_FAILED) {
				XYZ_DBG("map_elf: anon mmap vaddr=%lx len=%lx prot=%x failed errno=%d",
					 bias + vpage, mem_end - vpage,
					 map_prot, errno);
				return -errno;
			}
			if (map_prot != prot &&
			    mprotect((void *)(bias + vpage),
				     mem_end - vpage, prot) != 0)
				return -errno;
		}
	}

	unsigned long phdr_addr = 0;
	for (int i = 0; i < pe->phnum; i++) {
		const xyz_phdr_t *p = &pe->phdrs[i];
		if (p->p_type == PT_LOAD &&
		    ehp->e_phoff >= p->p_offset &&
		    ehp->e_phoff < p->p_offset + p->p_filesz) {
			phdr_addr = bias + p->p_vaddr +
				     (ehp->e_phoff - p->p_offset);
			break;
		}
	}
	if (phdr_addr == 0)
		phdr_addr = bias + ehp->e_phoff;

	out->bias = bias;
	out->entry = bias + ehp->e_entry;
	out->phdr = phdr_addr;
	out->phent = ehp->e_phentsize;
	out->phnum = ehp->e_phnum;
	out->map_start = track_start;
	out->map_end = track_end;
	return 0;
}

static int map_elf_path(const char *host_path, struct elf_loaded *out)
{
	int fd = open(host_path, O_RDONLY | O_CLOEXEC);
	if (fd < 0)
		return -errno;
	struct parsed_elf pe;
	int rc = parse_elf(fd, &pe);
	if (rc == 0)
		rc = map_elf(fd, &pe, out);
	close(fd);
	return rc;
}

/*
 * Reuse of a static ET_EXEC image remaps every read-only PT_LOAD segment
 * from the file, so guest writes or munmap() calls cannot persist into the
 * next exec.  All writable PT_LOAD segments are reset to their file contents
 * (and zero BSS), then their permissions are restored.
 */
static int remap_elf_readonly(int fd, const struct parsed_elf *pe,
			       unsigned long bias)
{
	unsigned long page = page_size();
	for (int i = 0; i < pe->phnum; i++) {
		const xyz_phdr_t *p = &pe->phdrs[i];
		if (p->p_type != PT_LOAD || p->p_memsz == 0 ||
		    (p->p_flags & PF_W))
			continue;
		if (!elf_load_range_valid(p, page))
			return -ENOEXEC;
		int prot = 0;
		if (p->p_flags & PF_R)
			prot |= PROT_READ;
		if (p->p_flags & PF_W)
			prot |= PROT_WRITE;
		if (p->p_flags & PF_X)
			prot |= PROT_EXEC;
		unsigned long vpage = align_down(p->p_vaddr, page);
		unsigned long file_end = p->p_vaddr + p->p_filesz;
		unsigned long file_map_end = align_up(file_end, page);
		unsigned long mem_end = align_up(p->p_vaddr + p->p_memsz,
						  page);
		int need_zero_tail = p->p_filesz > 0 &&
			p->p_memsz > p->p_filesz &&
			file_end < file_map_end;
		int map_prot = need_zero_tail ?
			(PROT_READ | PROT_WRITE) : prot;
		if (p->p_filesz > 0) {
			unsigned long file_off = align_down(p->p_offset, page);
			void *m = mmap((void *)(bias + vpage),
					file_map_end - vpage, map_prot,
					MAP_PRIVATE | MAP_FIXED, fd,
					(off_t)file_off);
			if (m == MAP_FAILED)
				return -errno;
		}
		if (need_zero_tail)
			memset((void *)(bias + file_end), 0,
			       file_map_end - file_end);
		if (p->p_memsz > p->p_filesz) {
			unsigned long anon_start = p->p_filesz > 0 ?
				file_map_end : vpage;
			if (anon_start < mem_end) {
				void *a = mmap((void *)(bias + anon_start),
						mem_end - anon_start,
						map_prot,
						MAP_PRIVATE | MAP_ANONYMOUS |
						MAP_FIXED, -1, 0);
				if (a == MAP_FAILED)
					return -errno;
			}
		}
		if (prot != map_prot &&
		    mprotect((void *)(bias + vpage), mem_end - vpage,
			     prot) != 0)
			return -errno;
	}
	return 0;
}

static int reset_elf_writable(const struct parsed_elf *pe, unsigned long bias)
{
	unsigned long page = page_size();
	for (int i = 0; i < pe->phnum; i++) {
		const xyz_phdr_t *p = &pe->phdrs[i];
		if (p->p_type != PT_LOAD || p->p_memsz == 0 ||
		    !(p->p_flags & PF_W))
			continue;
		int prot = 0;
		if (p->p_flags & PF_R)
			prot |= PROT_READ;
		if (p->p_flags & PF_W)
			prot |= PROT_WRITE;
		if (p->p_flags & PF_X)
			prot |= PROT_EXEC;

		unsigned long vpage = align_down(p->p_vaddr, page);
		unsigned long mem_end = align_up(p->p_vaddr + p->p_memsz, page);
		void *addr = (void *)(bias + vpage);
		size_t len = mem_end - vpage;
		if (mprotect(addr, len, prot) != 0)
			return -errno;
		if (madvise(addr, len, MADV_DONTNEED) != 0)
			return -errno;
		unsigned long file_end = bias + p->p_vaddr + p->p_filesz;
		unsigned long file_page_end = align_up(file_end, page);
		if (file_page_end > file_end)
			memset((void *)file_end, 0,
			       file_page_end - file_end);
	}
	return 0;
}

static int copy_string_to_stack(const char *src, unsigned long *top,
				 unsigned long stack_base, char **out)
{
	unsigned long addr = (unsigned long)src;
	char fast[XYZ_PATH_MAX];
	size_t fast_len = 0;
	int frc = xyz_read_cstr(g_loader_pid, addr, fast, sizeof(fast),
				 &fast_len);
	if (frc == 0) {
		if (*top < stack_base + 4096 + fast_len + 1)
			return -E2BIG;
		*top -= fast_len + 1;
		memcpy((void *)*top, fast, fast_len + 1);
		*out = (char *)*top;
		return 0;
	}
	if (frc != -ENAMETOOLONG)
		return frc;
	if (*top <= stack_base + 4096 + 1)
		return -E2BIG;
	size_t limit = (size_t)(*top - stack_base - 4096 - 1);
	if (limit > 128 * 1024 - 1)
		limit = 128 * 1024 - 1;
	size_t len = 0;
	char chunk[512];
	while (len < limit) {
		size_t want = limit - len;
		if (want > sizeof(chunk))
			want = sizeof(chunk);
		unsigned long cur = addr + len;
		size_t page_left = page_size() - (size_t)(cur & (page_size() - 1));
		if (want > page_left)
			want = page_left;
		if (want == 0)
			want = 1;
		if (xyz_mem_read(g_loader_pid, cur, chunk, want) < 0)
			return -EFAULT;
		for (size_t i = 0; i < want; i++) {
			if (chunk[i] == '\0') {
				len += i;
				goto found;
			}
		}
		len += want;
	}
	return -E2BIG;
found:
	if (*top < stack_base + 4096 + len + 1)
		return -E2BIG;
	*top -= len + 1;
	size_t done = 0;
	while (done <= len) {
		size_t want = len + 1 - done;
		if (want > sizeof(chunk))
			want = sizeof(chunk);
		if (xyz_mem_read(g_loader_pid, addr + done,
				  (void *)(*top + done), want) < 0)
			return -EFAULT;
		done += want;
	}
	*out = (char *)*top;
	return 0;
}

static int copy_raw_string_to_stack(const char *src, unsigned long *top,
				     unsigned long stack_base, char **out)
{
	size_t len = strlen(src);
	if (*top < stack_base + 4096 + len + 1)
		return -E2BIG;
	*top -= len + 1;
	memcpy((void *)*top, src, len + 1);
	*out = (char *)*top;
	return 0;
}

static int get_guest_stack(unsigned long *base, unsigned long *top)
{
	int next = (g_guest_stack_cur + 1) & 1;
	if (g_guest_stacks[next] == 0) {
		void *m = mmap(NULL, XYZ_GUEST_STACK,
				PROT_READ | PROT_WRITE,
				MAP_PRIVATE | MAP_ANONYMOUS | MAP_STACK, -1, 0);
		if (m == MAP_FAILED)
			return -errno;
		g_guest_stacks[next] = (unsigned long)m;
	}
	g_guest_stack_cur = next;
	*base = g_guest_stacks[next];
	*top = *base + XYZ_GUEST_STACK;
	return 0;
}

int xyz_loader_prepare(const char *host_path, const char *guest_path,
			char *const argv[], char *const envp[],
			unsigned long *entry_out, unsigned long *sp_out,
			pid_t loader_tid)
{
	capture_auxv();
	capture_engine_maps();
	g_loader_pid = loader_tid > 0 ?
loader_tid : getpid();

	int envc = 0;
	while (envp && envp[envc]) {
		if (envc >= XYZ_MAX_ARGS - 1)
			return -E2BIG;
		envc++;
	}

	const char *cur_host = host_path;
	const char *cur_guest = guest_path;
	char *const *cur_argv = argv;
	char *av_a[XYZ_MAX_ARGS];
	char *av_b[XYZ_MAX_ARGS];
	char **bufa = av_a;
	char **bufb = av_b;
	int depth = 0;

	int fd = -1;
	for (;;) {
		fd = open(cur_host, O_RDONLY | O_CLOEXEC);
		if (fd < 0)
			return -errno;
		int kind = xyz_shebang_fd(fd, g_chain_interp[depth],
					   sizeof(g_chain_interp[depth]),
					   g_chain_arg[depth],
					   sizeof(g_chain_arg[depth]));
		if (kind != 0)
			break;
		close(fd);
		if (depth >= 3)
			return -ELOOP;
		int rr = resolve_in_guest(g_chain_interp[depth],
					   g_chain_host[depth],
					   sizeof(g_chain_host[depth]));
		if (rr < 0)
			return rr;
		if (access(g_chain_host[depth], X_OK) != 0)
			return -errno;
		int n = 0;
		bufb[n++] = g_chain_interp[depth];
		if (g_chain_arg[depth][0])
			bufb[n++] = g_chain_arg[depth];
		bufb[n++] = (char *)cur_guest;
		for (int i = 1; cur_argv && cur_argv[i]; i++) {
			if (n >= XYZ_MAX_ARGS - 1)
				return -E2BIG;
			bufb[n++] = cur_argv[i];
		}
		bufb[n] = NULL;
		cur_argv = bufb;
		char **tmp = bufa;
		bufa = bufb;
		bufb = tmp;
		cur_guest = g_chain_interp[depth];
		cur_host = g_chain_host[depth];
		depth++;
	}

	int argc = 0;
	while (cur_argv && cur_argv[argc]) {
		if (argc >= XYZ_MAX_ARGS - 1) {
			close(fd);
			return -E2BIG;
		}
		argc++;
	}

	if (g_auxc == 0) {
		close(fd);
		return -ENOENT;
	}

	struct stat vst;
	if (fstat(fd, &vst) != 0) {
		close(fd);
		return -errno;
	}
	int reuse = g_img_valid && same_img_identity(&vst);

	char interp_host[XYZ_PATH_MAX];
	interp_host[0] = '\0';
	int has_interp_path = 0;
	int new_is_exec = 0;
	struct parsed_elf pe;

	if (reuse) {
		new_is_exec = 1;
	} else {
		int pr = parse_elf(fd, &pe);
		if (pr < 0) {
			close(fd);
			return pr;
		}
		new_is_exec = (pe.eh.e_type == ET_EXEC);
		if (new_is_exec &&
		    (g_engine_map_count == 0 ||
		     overlaps_engine(pe.low, pe.high))) {
			close(fd);
			return -EEXIST;
		}
		if (pe.has_interp_path) {
			char resolved[XYZ_PATH_MAX];
			int rr = resolve_in_guest(pe.interp_name, resolved,
						   sizeof(resolved));
			if (rr < 0) {
				close(fd);
				return rr;
			}
			if (access(resolved, X_OK) != 0) {
				int err = -errno;
				close(fd);
				return err;
			}
			strcpy(interp_host, resolved);
			has_interp_path = 1;
		}
	}

	unsigned long stack_base = 0, top = 0;
	int src = get_guest_stack(&stack_base, &top);
	if (src < 0) {
		if (fd >= 0)
			close(fd);
		return src;
	}

	char *argv_copy[XYZ_MAX_ARGS];
	char *envp_copy[XYZ_MAX_ARGS];
	for (int i = 0; i < argc; i++) {
		int rc = copy_string_to_stack(cur_argv[i], &top, stack_base,
					       &argv_copy[i]);
		if (rc < 0) {
			if (fd >= 0)
				close(fd);
			return rc;
		}
	}
	argv_copy[argc] = NULL;
	for (int i = 0; i < envc; i++) {
		int rc = copy_string_to_stack(envp[i], &top, stack_base,
					       &envp_copy[i]);
		if (rc < 0) {
			if (fd >= 0)
				close(fd);
			return rc;
		}
	}
	envp_copy[envc] = NULL;

	char *execfn = NULL;
	int rc = copy_raw_string_to_stack(cur_guest, &top, stack_base,
					   &execfn);
	if (rc < 0) {
		if (fd >= 0)
			close(fd);
		return rc;
	}

	struct elf_loaded main_elf;
	memset(&main_elf, 0, sizeof(main_elf));
	if (reuse) {
		int sr = xyz_stop_other_threads();
		if (sr < 0) {
			close(fd);
			return sr;
		}
		main_elf = g_cached_loaded;
		int rr = remap_elf_readonly(fd, &g_cached_elf,
					     main_elf.bias);
		if (rr == 0)
			rr = reset_elf_writable(&g_cached_elf, main_elf.bias);
		close(fd);
		if (rr < 0)
			return rr;
	} else {
		int mr = map_elf(fd, &pe, &main_elf);
		close(fd);
		if (mr < 0)
			return mr;
	}

	struct elf_loaded interp_elf;
	int has_interp = 0;
	memset(&interp_elf, 0, sizeof(interp_elf));
	if (has_interp_path) {
		int rc2 = map_elf_path(interp_host, &interp_elf);
		if (rc2 < 0) {
			if (!reuse)
				unmap_range(main_elf.map_start,
					     main_elf.map_end);
			return rc2;
		}
		has_interp = 1;
	}
	if (!reuse) {
		int sr = xyz_stop_other_threads();
		if (sr < 0) {
			unmap_range(main_elf.map_start, main_elf.map_end);
			if (has_interp)
				unmap_range(interp_elf.map_start,
					     interp_elf.map_end);
			return sr;
		}
	}

	if (!reuse) {
		/* Only drop the old image after every mapping succeeded. */
		unsigned long iks = has_interp ?
interp_elf.map_start : 0;
		unsigned long ike = has_interp ?
interp_elf.map_end : 0;
		unmap_excluding(g_old_main_start, g_old_main_end,
				 main_elf.map_start, main_elf.map_end,
				 iks, ike);
		unmap_excluding(g_old_interp_start, g_old_interp_end,
				 main_elf.map_start, main_elf.map_end,
				 iks, ike);
		g_cached_elf = pe;
		g_cached_loaded = main_elf;
	}

	g_img_valid = 0;
	g_old_main_start = main_elf.map_start;
	g_old_main_end = main_elf.map_end;
	if (has_interp) {
		g_old_interp_start = interp_elf.map_start;
		g_old_interp_end = interp_elf.map_end;
	} else {
		g_old_interp_start = g_old_interp_end = 0;
	}
	if (!has_interp_path && new_is_exec)
		save_img_identity(&vst);
	else
		g_img_valid = 0;

	char *self_guest = NULL;
	char canonical[XYZ_PATH_MAX];
	if (xyz_map_host_to_guest(cur_host, canonical,
				   sizeof(canonical)) == 0)
		self_guest = canonical;
	strcpy(xyz_self_exe_host, cur_host);
	strcpy(xyz_self_exe_guest, self_guest ? self_guest : cur_guest);

	unsigned long aux_type[XYZ_MAX_AUXV];
	unsigned long aux_val[XYZ_MAX_AUXV];
	int naux = 0;
	for (int i = 0; i < g_auxc; i++) {
		unsigned long t = g_auxv[i].type;
		unsigned long v = g_auxv[i].val;
		if (t == AT_PHDR || t == AT_PHENT || t == AT_PHNUM ||
		    t == AT_BASE || t == AT_ENTRY || t == AT_SECURE ||
		    t == AT_RANDOM || t == AT_EXECFN)
			continue;
		if (t == AT_PLATFORM || t == AT_BASE_PLATFORM) {
			char *cpy = NULL;
			if (copy_string_to_stack((const char *)v, &top,
						  stack_base, &cpy) == 0)
				v = (unsigned long)cpy;
		}
		if (naux < XYZ_MAX_AUXV - 8) {
			aux_type[naux] = t;
			aux_val[naux] = v;
			naux++;
		}
	}
	unsigned long rand_bytes_addr;
	if (top < stack_base + 4096 + 16)
		return -E2BIG;
	top -= 16;
	unsigned char *rb = (unsigned char *)top;
	for (int i = 0; i < 16; i++)
		rb[i] = (unsigned char)(0x5a ^ i);
	long gr = xyz_raw3(SYS_getrandom, (long)rb, 16, 0);
	if (gr != 16) {
		uint64_t seed = (uint64_t)(unsigned long)getpid() ^
				 (uint64_t)stack_base;
		for (int i = 0; i < 16; i++)
			rb[i] = (unsigned char)(seed >> (i * 3));
	}
	rand_bytes_addr = top;

	aux_type[naux] = AT_PHDR; aux_val[naux] = main_elf.phdr; naux++;
	aux_type[naux] = AT_PHENT; aux_val[naux] = main_elf.phent; naux++;
	aux_type[naux] = AT_PHNUM; aux_val[naux] = main_elf.phnum; naux++;
	aux_type[naux] = AT_BASE;
	aux_val[naux] = has_interp ? interp_elf.bias : 0;
	naux++;
	aux_type[naux] = AT_ENTRY; aux_val[naux] = main_elf.entry; naux++;
	aux_type[naux] = AT_SECURE; aux_val[naux] = 0; naux++;
	aux_type[naux] = AT_RANDOM; aux_val[naux] = rand_bytes_addr; naux++;
	aux_type[naux] = AT_EXECFN; aux_val[naux] = (unsigned long)execfn;
	naux++;

	unsigned long words = 1UL + (unsigned long)(argc + 1) +
			       (unsigned long)(envc + 1) +
			       2UL * (unsigned long)(naux + 1);
	if (top < stack_base + words * sizeof(unsigned long) + 4096)
		return -E2BIG;
	unsigned long sp = (top - words * sizeof(unsigned long)) & ~0xFUL;
	unsigned long *w = (unsigned long *)sp;
	*w++ = (unsigned long)argc;
	for (int i = 0; i < argc; i++)
		*w++ = (unsigned long)argv_copy[i];
	*w++ = 0;
	for (int i = 0; i < envc; i++)
		*w++ = (unsigned long)envp_copy[i];
	*w++ = 0;
	for (int i = 0; i < naux; i++) {
		*w++ = aux_type[i];
		*w++ = aux_val[i];
	}
	*w++ = 0;
	*w++ = 0;

	*entry_out = has_interp ? interp_elf.entry : main_elf.entry;
	*sp_out = sp;
	close_cloexec_fds();
	return 0;
}

int xyz_loader_exec(const char *host_path, const char *guest_path,
		     char *const argv[], char *const envp[])
{
	unsigned long entry = 0, sp = 0;
	int rc = xyz_loader_prepare(host_path, guest_path, argv, envp,
				     &entry, &sp, getpid());
	if (rc < 0)
		return rc;
	xyz_jump_to_guest(entry, sp);
}

void xyz_jump_to_guest(unsigned long entry, unsigned long sp)
{
#if defined(__x86_64__)
	__asm__ volatile(
		"mov %1, %%rsp\n\t"
		"xor %%rbx, %%rbx\n\t"
		"xor %%rcx, %%rcx\n\t"
		"xor %%rdx, %%rdx\n\t"
		"xor %%rsi, %%rsi\n\t"
		"xor %%rdi, %%rdi\n\t"
		"xor %%rbp, %%rbp\n\t"
		"xor %%r8, %%r8\n\t"
		"xor %%r9, %%r9\n\t"
		"xor %%r10, %%r10\n\t"
		"xor %%r11, %%r11\n\t"
		"xor %%r12, %%r12\n\t"
		"xor %%r13, %%r13\n\t"
		"xor %%r14, %%r14\n\t"
		"xor %%r15, %%r15\n\t"
		"jmp *%0\n\t"
		:
		: "a"(entry), "r"(sp)
		: "memory");
#elif defined(__aarch64__)
	register unsigned long entry_reg __asm__("x16") = entry;
	register unsigned long sp_reg __asm__("x17") = sp;
	__asm__ volatile(
		"mov sp, %1\n\t"
		"mov x0, xzr\n\t"
		"mov x1, xzr\n\t"
		"mov x2, xzr\n\t"
		"mov x3, xzr\n\t"
		"mov x4, xzr\n\t"
		"mov x5, xzr\n\t"
		"mov x6, xzr\n\t"
		"mov x7, xzr\n\t"
		"mov x8, xzr\n\t"
		"mov x9, xzr\n\t"
		"mov x10, xzr\n\t"
		"mov x11, xzr\n\t"
		"mov x12, xzr\n\t"
		"mov x13, xzr\n\t"
		"mov x14, xzr\n\t"
		"mov x15, xzr\n\t"
		"mov x17, xzr\n\t"
		"mov x18, xzr\n\t"
		"mov x19, xzr\n\t"
		"mov x20, xzr\n\t"
		"mov x21, xzr\n\t"
		"mov x22, xzr\n\t"
		"mov x23, xzr\n\t"
		"mov x24, xzr\n\t"
		"mov x25, xzr\n\t"
		"mov x26, xzr\n\t"
		"mov x27, xzr\n\t"
		"mov x28, xzr\n\t"
		"mov x29, xzr\n\t"
		"mov x30, xzr\n\t"
		"br %0\n\t"
		:
		: "r"(entry_reg), "r"(sp_reg)
		: "memory");
#else /* __arm__ */
	register unsigned long entry_reg __asm__("r12") = entry;
	register unsigned long sp_reg __asm__("r10") = sp;
	__asm__ volatile(
		"mov sp, %1\n\t"
		"mov r0, #0\n\t"
		"mov r1, #0\n\t"
		"mov r2, #0\n\t"
		"mov r3, #0\n\t"
		"mov r4, #0\n\t"
		"mov r5, #0\n\t"
		"mov r6, #0\n\t"
		"mov r7, #0\n\t"
		"mov r8, #0\n\t"
		"mov r9, #0\n\t"
		"mov lr, #0\n\t"
		"bx %0\n\t"
		:
		: "r"(entry_reg), "r"(sp_reg)
		: "memory");
#endif
	__builtin_unreachable();
}

#else /* 32-bit i386 keeps using the ptrace engine */

int xyz_loader_prepare(const char *host_path, const char *guest_path,
			char *const argv[], char *const envp[],
			unsigned long *entry_out, unsigned long *sp_out,
			pid_t loader_tid)
{
	(void)host_path; (void)guest_path; (void)argv; (void)envp;
	(void)entry_out; (void)sp_out; (void)loader_tid;
	return -ENOSYS;
}

int xyz_loader_exec(const char *host_path, const char *guest_path,
		     char *const argv[], char *const envp[])
{
	(void)host_path; (void)guest_path; (void)argv; (void)envp;
	return -ENOSYS;
}

void xyz_jump_to_guest(unsigned long entry, unsigned long sp)
{
	(void)entry; (void)sp;
	__builtin_unreachable();
}

#endif
