/* Oracle for the link2symlink helpers the Rust port has to match.
 * Links against the real proot objects, so the helpers run exactly as
 * they do in the app. Cases are a fixed table; each result is printed
 * as one JSON line. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <linux/limits.h>
#include <dirent.h>
#include <unistd.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <errno.h>
#include "tracee/tracee.h"

bool is_intermediate_of(const char *link, const char *final);
bool have_same_directory_name(const char *path1, const char *path2);
int get_link_count(const char *host_path);
int name_link_count(const char final[PATH_MAX], int link_count, char new_final[PATH_MAX]);
bool is_name_of_chain(const char link[PATH_MAX], const char intermediate[PATH_MAX]);
bool is_final_name_of(const char *path, const char *intermediate);
size_t hash_lost_intermediate(const char *intermediate);
bool is_internal_file(const char path[PATH_MAX], unsigned char type);
int replace_symlink(const char path[PATH_MAX], const char target[PATH_MAX]);
bool in_same_directory(const char *path1, const char *path2);
bool is_same_entry(const char *path1, const char *path2);
bool is_lost_intermediate(const char *intermediate);
void remember_lost_intermediate(const char *intermediate);
bool find_moved_final(const char intermediate[PATH_MAX], const char final[PATH_MAX], char moved[PATH_MAX]);
bool find_moved_intermediate(const char link[PATH_MAX], const char intermediate[PATH_MAX], char moved[PATH_MAX]);
int resolve_faked_hard_link(const char link[PATH_MAX], char final[PATH_MAX]);
int read_intermediate(const char intermediate[PATH_MAX], char final[PATH_MAX]);
int find_intermediate(const char final[PATH_MAX], char intermediate[PATH_MAX]);
int readlink_proc(const Tracee *tracee, char result[PATH_MAX], const char base[PATH_MAX], const char component[NAME_MAX], int comparison);
ssize_t readlink_proc2_exported(const Tracee *tracee, char result[PATH_MAX], const char referer[PATH_MAX]);
bool is_intermediate_of(const char *link, const char *final);
bool in_same_directory(const char *path1, const char *path2);
bool is_same_entry(const char *path1, const char *path2);
bool find_moved_final(const char intermediate[PATH_MAX], const char final[PATH_MAX], char moved[PATH_MAX]);
int resolve_faked_hard_link(const char link[PATH_MAX], char final[PATH_MAX]);
int readlink_proc(const Tracee *tracee, char result[PATH_MAX], const char base[PATH_MAX], const char component[NAME_MAX], int comparison);
int read_chain_link(const char path[PATH_MAX], char target[PATH_MAX]);

static void jstr(const char *s)
{
	if (s == NULL) { fputs("null", stdout); return; }
	putchar('"');
	for (; *s; s++) {
		unsigned char c = *s;
		if (c == '"' || c == '\\') printf("\\%c", c);
		else if (c < 0x20) printf("\\u%04x", c);
		else putchar(c);
	}
	putchar('"');
}

/* The tree's base: /tmp normally; L2S_BASE overrides it (this sandbox mangles
 * symlinks in /tmp, so it ran with a home directory). */
static const char *base_dir(void)
{
	const char *base = getenv("L2S_BASE");
	return base != NULL ? base : "/tmp";
}

int main(void)
{
	static const struct { int fn; const char *a, *b; } str_cases[] = {
		/* is_intermediate_of */
		{0, "/d/.l2s.foo1234", "/d/.l2s.foo1234.3"},
		{0, "/d/.l2s.foo1234", "/d/.l2s.foo1234"},
		{0, "/d/.l2s.foo1234", "/d/.l2s.foo1234x.3"},
		{0, "/d/.l2s.foo1234", "/d/.l2s.foox1234.3"},
		{0, "/d/.l2s.foo1234", "/e/.l2s.foo1234.3"},
		{0, "no-slash", "/d/.l2s.foo1234.3"},
		{0, "/d/.proot.l2s.foo1234", "/d/.proot.l2s.foo1234.3"},
		{0, "/d/.l2s.foo1234", "/d/.l2s.foo1234.3.4"},
		{0, "/d/.l2s.1234", "/d/.l2s.1234.0"},
		{0, "", ""},
		/* have_same_directory_name */
		{1, "/a/b/c", "/a/b/d"},
		{1, "/a/b/c", "/a/c/d"},
		{1, "/a/b/", "/a/b/"},
		{1, "/x", "/y"},
		{1, "no-slash", "/a/b"},
		{1, "/home/user/x", "/home/user/y"},
		{1, "//a//b", "//a//c"},
		{1, "/", "/"},
		/* get_link_count */
		{2, "/d/.l2s.foo12.1234", NULL},
		{2, "/d/.l2s.foo.1234", NULL},
		{2, "/d/.l2s.foo.12345", NULL},
		{2, "/d/.l2s.foo.012345", NULL},
		{2, "/d/.l2s.foo.123456789", NULL},
		{2, "/d/.l2s.foo.1234567890", NULL},
		{2, "/d/.l2s.foo.123", NULL},
		{2, "/d/.l2s.foo.12a4", NULL},
		{2, "/d/.l2s.foo", NULL},
		{2, "/d/.l2s.1234", NULL},
		{2, "/d/.l2sx.foo.1234", NULL},
		{2, "no-slash", NULL},
		{2, "/d/.proot.l2s.foo.1234", NULL},
		{2, "/d/.l2s.foo.0000", NULL},
		{2, "/d/.l2s.foo.10000", NULL},
		{2, "/d/.l2s.foo.999999999", NULL},
		{2, "/d/.l2s.foo.1234567890", NULL},
		{2, "/d/.l2s.foo.012345678", NULL},
		{2, "/d/.l2s.foo.0123456789", NULL},
		{2, "/d/.l2s.123", NULL},
		{2, "/d/.l2s.12345", NULL},
		{2, "/d/.l2s..1234", NULL},
		/* is_name_of_chain */
		{4, "/d/.l2s.foo1234.3", "/d/.l2s.foo1234"},
		{4, "/d/.l2s.foo1234", "/d/.l2s.foo1234"},
		{4, "/d/.l2s.foo1234.3", "/d/.l2s.foo1"},
		{4, "/d/.l2s.foo1234.3", "/d/.l2s.foo1234x"},
		{4, "/d/.l2s.foo1234x", "/d/.l2s.foo1234"},
		{4, "/d/.l2s.foo1234.abc", "/d/.l2s.foo1234"},
		{4, "/d/.l2s.foo1234.3", "/e/.l2s.foo1234"},
		{4, "/d/.l2s.foo1234.3", "/d/other/.l2s.foo1234"},
		{4, "no-slash", "/d/.l2s.foo1234"},
		{4, "/d/.l2s.foo1234.1234", "/d/.l2s.foo1234"},
		/* is_final_name_of */
		{5, "/d/.l2s.foo12.3", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12.3x", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12.x", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12.1234", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12.abc", "/d/.l2s.foo12"},
		{5, "/x", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12.1234567890", "/d/.l2s.foo12"},
		{5, "/d/.l2s.foo12.0123456789", "/d/.l2s.foo12"},
		/* hash_lost_intermediate */
		{6, "", NULL},
		{6, "/d/.l2s.foo12", NULL},
		{6, "a", NULL},
		{6, "abc", NULL},
		{6, "日本語", NULL},
	};
	size_t i;
	for (i = 0; i < sizeof(str_cases)/sizeof(str_cases[0]); i++) {
		int fn = str_cases[i].fn;
		const char *a = str_cases[i].a, *b = str_cases[i].b;
		switch (fn) {
		case 0: printf("{\"fn\":\"is_intermediate_of\",\"args\":["); jstr(a); printf(","); jstr(b);
			printf("],\"ok\":%s}\n", is_intermediate_of(a, b) ? "true" : "false"); break;
		case 1: printf("{\"fn\":\"have_same_directory_name\",\"args\":["); jstr(a); printf(","); jstr(b);
			printf("],\"ok\":%s}\n", have_same_directory_name(a, b) ? "true" : "false"); break;
		case 2: printf("{\"fn\":\"get_link_count\",\"args\":["); jstr(a);
			printf("],\"ok\":%d}\n", get_link_count(a)); break;
		case 4: printf("{\"fn\":\"is_name_of_chain\",\"args\":["); jstr(a); printf(","); jstr(b);
			printf("],\"ok\":%s}\n", is_name_of_chain(a, b) ? "true" : "false"); break;
		case 5: printf("{\"fn\":\"is_final_name_of\",\"args\":["); jstr(a); printf(","); jstr(b);
			printf("],\"ok\":%s}\n", is_final_name_of(a, b) ? "true" : "false"); break;
		case 6: printf("{\"fn\":\"hash_lost_intermediate\",\"args\":["); jstr(a);
			printf("],\"ok\":%zu}\n", hash_lost_intermediate(a)); break;
		}
	}

	/* name_link_count: writes into a PATH_MAX buffer. */
	static const struct { const char *final; int count; } nc_cases[] = {
		{"/d/.l2s.foo12.3", 4},
		{"/d/.l2s.foo.9999", 10000},
		{"/d/.l2s.foo.1", 0},
		{"/d/.l2s.foo.1234", -1},
		{"/d/.l2s.foo.1234", 123456789},
		{"/d/.l2s.foo", 7},
		{"/d/.l2s.a.b.c.1", 42},
		{"/d/.l2s.foo.1234", -2147483648},
	};
	for (i = 0; i < sizeof(nc_cases)/sizeof(nc_cases[0]); i++) {
		char out[PATH_MAX];
		memset(out, 'Z', sizeof(out));
		int st = name_link_count(nc_cases[i].final, nc_cases[i].count, out);
		printf("{\"fn\":\"name_link_count\",\"args\":[");
		jstr(nc_cases[i].final);
		printf(",%d],\"ok\":%d,\"out\":", nc_cases[i].count, st);
		if (st == 0) jstr(out); else printf("null");
		printf("}\n");
	}
	/* find_moved_intermediate: a chain whose directory was renamed.
	 * final: <B>/old/.l2s.x1234.0001, intermediate: <B>/old/.l2s.x1234,
	 * link: <B>/new/.l2s.link1234 (the intermediate moved to new/).
	 * The intermediate points to the final at its old path. */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-mi-XXXXXX", base_dir());
		char *base = mkdtemp(tmpl);
		if (base == NULL) { perror("mkdtemp"); return 1; }
		char p[PATH_MAX];
		snprintf(p, sizeof(p), "%s/old", base); mkdir(p, 0700);
		snprintf(p, sizeof(p), "%s/new", base); mkdir(p, 0700);
		char old_final[PATH_MAX], old_inter[PATH_MAX], new_link[PATH_MAX];
		snprintf(old_final, sizeof(old_final), "%s/old/.l2s.x1234.0001", base);
		FILE *f = fopen(old_final, "w"); if (f) fclose(f);
		snprintf(old_inter, sizeof(old_inter), "%s/old/.l2s.x1234", base);
		symlink(old_final, old_inter);
		snprintf(new_link, sizeof(new_link), "%s/new/.l2s.link1234", base);
		symlink(old_inter, new_link);
		char moved[PATH_MAX];
		moved[0] = 0;
		bool found = find_moved_intermediate(new_link, old_inter, moved);
		printf("{\"fn\":\"find_moved_intermediate\",\"base\":"); jstr(base);
		printf(",\"args\":["); jstr(new_link); printf(","); jstr(old_inter);
		printf("],\"ok\":%s,\"out\":", found ? "true" : "false"); jstr(found ? moved : NULL); printf("}\n");

		/* not found: nothing of that name below the link's directory */
		char lonely[PATH_MAX];
		snprintf(lonely, sizeof(lonely), "%s/new/.l2s.zzz9999", base);
		f = fopen(lonely, "w"); if (f) fclose(f);
		moved[0] = 0;
		found = find_moved_intermediate(new_link, lonely, moved);
		printf("{\"fn\":\"find_moved_intermediate\",\"base\":"); jstr(base);
		printf(",\"args\":["); jstr(new_link); printf(","); jstr(lonely);
		printf("],\"ok\":%s,\"out\":", found ? "true" : "false"); jstr(found ? moved : NULL); printf("}\n");

		/* found: the intermediate moved along with its directory and
		 * still points at the final at its old path; the link points
		 * at the intermediate's old path, which is gone. */
		char gone_inter[PATH_MAX], moved_inter[PATH_MAX], final_path[PATH_MAX], link2[PATH_MAX];
		snprintf(final_path, sizeof(final_path), "%s/old/.l2s.y1234.0005", base);
		f = fopen(final_path, "w"); if (f) fclose(f);
		snprintf(moved_inter, sizeof(moved_inter), "%s/new/.l2s.y1234", base);
		symlink(final_path, moved_inter);
		snprintf(gone_inter, sizeof(gone_inter), "%s/old/.l2s.y1234", base);
		snprintf(link2, sizeof(link2), "%s/new/.l2s.link5678", base);
		symlink(gone_inter, link2);
		moved[0] = 0;
		found = find_moved_intermediate(link2, gone_inter, moved);
		printf("{\"fn\":\"find_moved_intermediate\",\"base\":"); jstr(base);
		printf(",\"args\":["); jstr(link2); printf(","); jstr(gone_inter);
		printf("],\"ok\":%s,\"out\":", found ? "true" : "false"); jstr(found ? moved : NULL); printf("}\n");
	}
	/* The lost_intermediates table: remember replaces on a hash collision. */
	{
		static const char *lost_cases[] = { "/d/.l2s.a1234", "/d/.l2s.b1234", "", "x", "/d/.l2s.a1234" };
		for (i = 0; i < sizeof(lost_cases)/sizeof(lost_cases[0]); i++) {
			bool before = is_lost_intermediate(lost_cases[i]);
			remember_lost_intermediate(lost_cases[i]);
			bool after = is_lost_intermediate(lost_cases[i]);
			printf("{\"fn\":\"lost_intermediate\",\"args\":["); jstr(lost_cases[i]);
			printf("],\"before\":%s,\"after\":%s,\"hash\":%zu}\n",
				before ? "true" : "false", after ? "true" : "false", hash_lost_intermediate(lost_cases[i]));
		}
	}
	/* is_same_entry: the same string, or the same name in the same directory. */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-se-XXXXXX", base_dir());
		char *base = mkdtemp(tmpl);
		if (base == NULL) { perror("mkdtemp"); return 1; }
		char p[PATH_MAX];
		snprintf(p, sizeof(p), "%s/d1", base); mkdir(p, 0700);
		snprintf(p, sizeof(p), "%s/d1x", base); symlink("d1", p);
		static const char *se_cases[][2] = {
			{"@B@/d1/x", "@B@/d1/x"},
			{"@B@/d1/x", "@B@/d1/y"},
			{"@B@/d1/x", "@B@/d2/x"},
			{"@B@/d1x/x", "@B@/d1/x"},
			{"@B@/d1/x", "@B@/./d1/x"},
			{"x", "x"},
			{"x", "y"},
			{"@B@/d1/", "@B@/d1/"},
			{"a/b", "c/b"},
		};
		for (i = 0; i < sizeof(se_cases)/sizeof(se_cases[0]); i++) {
			char a[PATH_MAX], b[PATH_MAX];
			const char *qa = se_cases[i][0], *qb = se_cases[i][1];
			const char *sa = strstr(qa, "@B@"), *sb = strstr(qb, "@B@");
			if (sa) snprintf(a, sizeof(a), "%.*s%s%s", (int)(sa - qa), qa, base, sa + 3); else snprintf(a, sizeof(a), "%s", qa);
			if (sb) snprintf(b, sizeof(b), "%.*s%s%s", (int)(sb - qb), qb, base, sb + 3); else snprintf(b, sizeof(b), "%s", qb);
			printf("{\"fn\":\"is_same_entry\",\"base\":"); jstr(base);
			printf(",\"args\":["); jstr(a); printf(","); jstr(b);
			printf("],\"ok\":%s}\n", is_same_entry(a, b) ? "true" : "false");
		}
	}
	/* in_same_directory: path strings first, then the identity of both
	 * directories when they are spelled differently. */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-sd-XXXXXX", base_dir());
		char *base = mkdtemp(tmpl);
		if (base == NULL) { perror("mkdtemp"); return 1; }
		char p[PATH_MAX];
		snprintf(p, sizeof(p), "%s/d1", base); mkdir(p, 0700);
		snprintf(p, sizeof(p), "%s/d2", base); mkdir(p, 0700);
		snprintf(p, sizeof(p), "%s/d1x", base); symlink("d1", p);

		static const struct { const char *a, *b; } sd_cases[] = {
			{"@B@/d1/x", "@B@/d1/y"},
			{"@B@/d1/x", "@B@/d2/y"},
			{"@B@/d1/x", "@B@/./d1/y"},
			{"@B@/d1x/x", "@B@/d1/y"},
			{"@B@/d1/x", "@B@/d1x/y"},
			{"@B@/nope/x", "@B@/d1/y"},
			{"x", "@B@/d1/y"},
			{"/x", "/y"},
			{"@B@/d1/x/", "@B@/d1/y"},
			{"@B@/d1", "@B@/d1/x"},
			{"@B@/d1//x", "@B@/d1/y"},
			{"@B@/d1/x", "@B@/d2"},
		};
		for (i = 0; i < sizeof(sd_cases)/sizeof(sd_cases[0]); i++) {
			char a[PATH_MAX], b[PATH_MAX];
			const char *qa = sd_cases[i].a, *qb = sd_cases[i].b;
			const char *sa = strstr(qa, "@B@"), *sb = strstr(qb, "@B@");
			if (sa) snprintf(a, sizeof(a), "%.*s%s%s", (int)(sa - qa), qa, base, sa + 3); else snprintf(a, sizeof(a), "%s", qa);
			if (sb) snprintf(b, sizeof(b), "%.*s%s%s", (int)(sb - qb), qb, base, sb + 3); else snprintf(b, sizeof(b), "%s", qb);
			printf("{\"fn\":\"in_same_directory\",\"base\":");
			jstr(base);
			printf(",\"args\":["); jstr(a); printf(","); jstr(b);
			printf("],\"ok\":%s}\n", in_same_directory(a, b) ? "true" : "false");
		}
	}
	/* find_moved_final: splice the final's name into the intermediate's
	 * directory and lstat it (a regular file only, not a symlink). */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-mv-XXXXXX", base_dir());
		char *dir = mkdtemp(tmpl);
		if (dir == NULL) { perror("mkdtemp"); return 1; }
		char p[PATH_MAX];
		snprintf(p, sizeof(p), "%s/reg.0001", dir); FILE *f = fopen(p, "w"); if (f) fclose(f);
		snprintf(p, sizeof(p), "%s/lnk.0001", dir); symlink("reg.0001", p);

		static const char *mv_cases[][2] = {
			{"/gone/dir/inter1234", "/moved/final1234.0001"},
			{"/gone/dir/inter1234", "/moved/reg.0001"},
			{"/gone/dir/inter1234", "/moved/lnk.0001"},
			{"/gone/dir/inter1234", "/moved/missing.0001"},
			{"no-slash", "/moved/reg.0001"},
			{"/gone/dir/", "/moved/reg.0001"},
		};
		for (i = 0; i < sizeof(mv_cases)/sizeof(mv_cases[0]); i++) {
			char intermediate[PATH_MAX], final[PATH_MAX], moved[PATH_MAX];
			const char *iv = mv_cases[i][0], *fv = mv_cases[i][1];
			/* "/gone/dir" is @dir, "/moved" is @dir as well */
			if (strncmp(iv, "/gone/dir", 9) == 0)
				snprintf(intermediate, sizeof(intermediate), "%s%s", dir, iv + 9);
			else
				snprintf(intermediate, sizeof(intermediate), "%s", iv);
			if (strncmp(fv, "/moved", 6) == 0)
				snprintf(final, sizeof(final), "%s%s", dir, fv + 6);
			else
				snprintf(final, sizeof(final), "%s", fv);
			moved[0] = 0;
			bool found = find_moved_final(intermediate, final, moved);
			printf("{\"fn\":\"find_moved_final\",\"base\":");
			jstr(dir);
			printf(",\"args\":["); jstr(intermediate); printf(","); jstr(final);
			printf("],\"ok\":%s,\"out\":", found ? "true" : "false"); jstr(found ? moved : NULL); printf("}\n");
		}
	}
	/* resolve_faked_hard_link: follow link -> intermediate -> final with
	 * plain names (the l2s directory is not involved here). */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-rf-XXXXXX", base_dir());
		char *dir = mkdtemp(tmpl);
		if (dir == NULL) { perror("mkdtemp"); return 1; }
		char p[PATH_MAX];
		/* a chain: faked-link -> intermediate -> final */
		FILE *f = fopen((snprintf(p, sizeof(p), "%s/.l2s.chain1234.0002", dir), p), "w"); if (f) fclose(f);
		char t[PATH_MAX];
		snprintf(t, sizeof(t), "%s/.l2s.chain1234.0002", dir);
		snprintf(p, sizeof(p), "%s/.l2s.chain1234", dir); symlink(t, p);
		char t2[PATH_MAX];
		snprintf(t2, sizeof(t2), "%s/.l2s.chain1234", dir);
		snprintf(p, sizeof(p), "%s/faked-link", dir); symlink(t2, p);
		/* a plain link -> a file that is not an intermediate */
		f = fopen((snprintf(p, sizeof(p), "%s/plain.0002", dir), p), "w"); if (f) fclose(f);
		snprintf(t, sizeof(t), "%s/plain.0002", dir);
		snprintf(p, sizeof(p), "%s/plain-link", dir); symlink(t, p);
		/* a dangling link */
		snprintf(p, sizeof(p), "%s/dangling-link", dir); symlink("missing-target", p);

		static const char *rf_cases[] = {"faked-link", "plain-link", "dangling-link", "missing-link"};
		for (i = 0; i < sizeof(rf_cases)/sizeof(rf_cases[0]); i++) {
			char link[PATH_MAX], fin[PATH_MAX];
			snprintf(link, sizeof(link), "%s/%s", dir, rf_cases[i]);
			fin[0] = 0;
			int st = resolve_faked_hard_link(link, fin);
			if (getenv("L2S_DEBUG")) {
				char t1[PATH_MAX], t2[PATH_MAX];
				int r1 = read_chain_link(link, t1);
				int r2 = r1 == 0 ? read_chain_link(t1, t2) : -1;
				fprintf(stderr, "link=%s r1=%d t1=%s r2=%d t2=%s inter_of=%d\n", link, r1, r1 == 0 ? t1 : "-", r2, r2 == 0 ? t2 : "-", r1 == 0 ? is_intermediate_of(link, t1) : -1);
			}
			printf("{\"fn\":\"resolve_faked_hard_link\",\"base\":");
			jstr(dir);
			printf(",\"args\":["); jstr(link);
			printf("],\"ok\":%d,\"out\":", st);
			jstr(st == 0 ? fin : NULL); printf("}\n");
		}
	}
	/* replace_symlink: repair a dangling chain link to a plain target. */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-rs-XXXXXX", base_dir());
		char *dir = mkdtemp(tmpl);
		if (dir == NULL) { perror("mkdtemp"); return 1; }
		char link[PATH_MAX], gone[PATH_MAX], tgt[PATH_MAX];
		snprintf(link, sizeof(link), "%s/chain-link", dir);
		snprintf(gone, sizeof(gone), "%s/gone", dir);
		snprintf(tgt, sizeof(tgt), "%s/plain-target", dir);
		FILE *f = fopen(tgt, "w"); if (f) fclose(f);
		symlink(gone, link);
		int st = replace_symlink(link, tgt);
		char now[PATH_MAX]; int n = readlink(link, now, sizeof(now) - 1); if (n > 0) now[n] = 0; else now[0] = 0;
		printf("{\"fn\":\"replace_symlink\",\"args\":[");
		jstr(link); printf(","); jstr(tgt);
		printf("],\"ok\":%d,\"out\":", st); jstr(n > 0 ? now : NULL); printf("}\n");
		/* the temporary link is renamed away: only the link is left */
	}
	/* is_internal_file: a tree in a tmpdir, PROOT_L2S_DIR set, then one
	 * line per entry asked about. */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-fs-XXXXXX", base_dir());
		char *dir = mkdtemp(tmpl);
		if (dir == NULL) { perror("mkdtemp"); return 1; }
		setenv("PROOT_L2S_DIR", dir, 1);

		char path[PATH_MAX];
		snprintf(path, sizeof(path), "%s/.l2s.abc.1234", dir);
		FILE *f = fopen(path, "w"); if (f) fclose(f);
		char tgt[PATH_MAX];
		snprintf(tgt, sizeof(tgt), "%s/.l2s.abc1234.0001", dir);
		snprintf(path, sizeof(path), "%s/.l2s.abc1234", dir);
		symlink(tgt, path);                       /* intermediate -> its final .l2s.abc1234.1 */
		snprintf(path, sizeof(path), "%s/.l2s.abc1234.0001", dir);
		f = fopen(path, "w"); if (f) fclose(f);   /* the final, a regular file */
		snprintf(tgt, sizeof(tgt), "%s/.l2s.def.4321.2", dir);
		snprintf(path, sizeof(path), "%s/.l2s.def.4321", dir);
		symlink(tgt, path);                       /* intermediate of .l2s.def.4321.2 */
		snprintf(path, sizeof(path), "%s/.l2s.def.4321.2", dir);
		f = fopen(path, "w"); if (f) fclose(f);
		snprintf(path, sizeof(path), "%s/.l2s.ghi.1111", dir);
		symlink("/elsewhere/.l2s.ghi.1111.5", path); /* points outside */
		snprintf(tgt, sizeof(tgt), "%s/.l2s.xyz.2222.5", dir);
		snprintf(path, sizeof(path), "%s/.l2s.jkl.2222", dir);
		symlink(tgt, path);                       /* name does not match its target */
		snprintf(path, sizeof(path), "%s/.l2s.mno.3333", dir);
		f = fopen(path, "w"); if (f) fclose(f);   /* a plain file with a count in its name */
		snprintf(path, sizeof(path), "%s/.l2s.pqr.4444.3", dir);
		f = fopen(path, "w"); if (f) fclose(f);   /* a final whose intermediate is missing */
		snprintf(path, sizeof(path), "%s/plain.txt", dir);
		f = fopen(path, "w"); if (f) fclose(f);
		snprintf(path, sizeof(path), "%s/.other.5555.2", dir);
		f = fopen(path, "w"); if (f) fclose(f);

		static const struct { const char *name; unsigned char type; } fs_cases[] = {
			{".proot.l2s.abc1234", DT_LNK},
			{".proot.l2s.abc1234", DT_UNKNOWN},
			{".proot.l2s.abc1234.0001", DT_REG},
			{".proot.l2s.abc1234.0001", DT_UNKNOWN},
			{".proot.l2s.def.4321", DT_LNK},
			{".proot.l2s.def.4321", DT_UNKNOWN},
			{".proot.l2s.def.4321.2", DT_REG},
			{".proot.l2s.ghi.1111", DT_LNK},
			{".proot.l2s.jkl.2222", DT_LNK},
			{".proot.l2s.mno.3333", DT_REG},
			{".proot.l2s.mno.3333", DT_UNKNOWN},
			{".proot.l2s.pqr.4444.3", DT_REG},
			{".proot.l2s.pqr.4444.3", DT_UNKNOWN},
			{"plain.txt", DT_REG},
			{".other.5555.2", DT_REG},
			{".proot.l2s.missing.9999", DT_UNKNOWN},
			{".proot.l2s.missing.9999", DT_REG},
		};
		if (getenv("L2S_DEBUG")) {
			char cmd[PATH_MAX + 32];
			snprintf(cmd, sizeof(cmd), "ls -la %s", dir);
			system(cmd);
		}
		for (i = 0; i < sizeof(fs_cases)/sizeof(fs_cases[0]); i++) {
			snprintf(path, sizeof(path), "%s/%s", dir, fs_cases[i].name);
			if (getenv("L2S_DEBUG")) {
				struct stat st;
				int ls = lstat(path, &st);
				fprintf(stderr, "mode=%o type=%d isreg=%d\n", ls == 0 ? (unsigned)st.st_mode : 0, fs_cases[i].type, ls == 0 ? S_ISREG(st.st_mode) : -1);
			}
			if (getenv("L2S_DEBUG")) {
				char t[PATH_MAX]; struct stat st;
				int n = readlink(path, t, sizeof(t) - 1);
				if (n > 0) t[n] = 0;
				int ls = lstat(path, &st);
				fprintf(stderr, "%s: readlink=%d(%s) lstat=%d S_ISLNK=%d\n", path, n, n > 0 ? t : "-", ls, ls == 0 && S_ISLNK(st.st_mode));
			}
			printf("{\"fn\":\"is_internal_file\",\"args\":[");
			jstr(path);
			printf(",%d],\"ok\":%s}\n", fs_cases[i].type,
				is_internal_file(path, fs_cases[i].type) ? "true" : "false");
			if (getenv("L2S_DEBUG")) {
				char tgt[PATH_MAX];
				{ char raw[PATH_MAX]; int n = readlink(path, raw, sizeof(raw) - 1); if (n > 0) raw[n] = 0; fprintf(stderr, "RAW readlink=%d [%s] errno=%d\n", n, n > 0 ? raw : "-", errno); }
				int rc = read_chain_link(path, tgt);
				int base = 0;
				if (rc == 0) {
					const char *nm = strrchr(path, '/'); size_t bl = nm ? (size_t)(nm - path) : 0;
					char bp[PATH_MAX]; memcpy(bp, path, bl); bp[bl] = 0;
					char ft[PATH_MAX]; snprintf(ft, sizeof(ft), "%s/%s", bp, strrchr(tgt, '/') + 1);
					base = is_intermediate_of(path, ft);
					fprintf(stderr, "link=[%s] final=[%s] len(link_name)=%zu starts=%d final_name=[%s] dot=%d count=%d\n", path, ft, strlen(strrchr(path,'/')+1), strncmp(strrchr(path,'/')+1, ".l2s.", 5) == 0, strrchr(ft,'/')+1, strrchr(ft,'/')[strlen(strrchr(path,'/')+1)], get_link_count(ft));
				}
				fprintf(stderr, "chain=%d target=%s inter_of=%d same_dir=%d lstat=%d inter_abs=%d\n", rc, rc == 0 ? tgt : "-",
					rc == 0 ? is_intermediate_of(path, tgt) : -1,
					rc == 0 ? in_same_directory(path, tgt) : -1,
					rc == 0 ? (lstat(tgt, &(struct stat){0}) == 0 ? 0 : -1) : -1, base);
			}
		}
	}
	/* find_intermediate: the intermediate of a final is the name up to its
	 * last dot; it has to point to the same file. */
	{
		char tmpl[PATH_MAX]; snprintf(tmpl, sizeof(tmpl), "%s/l2s-fi-XXXXXX", base_dir());
		char *dir = mkdtemp(tmpl);
		if (dir == NULL) { perror("mkdtemp"); return 1; }
		char p[PATH_MAX], t[PATH_MAX];
		/* a good chain: .l2s.good1234 -> .l2s.good1234.0001, the absolute
		 * host path the extension writes */
		snprintf(p, sizeof(p), "%s/.l2s.good1234.0001", dir);
		FILE *f = fopen(p, "w"); if (f) fclose(f);
		snprintf(t, sizeof(t), "%s", p);
		snprintf(p, sizeof(p), "%s/.l2s.good1234", dir); symlink(t, p);
		/* a broken chain: the intermediate points elsewhere */
		snprintf(p, sizeof(p), "%s/.l2s.bad1234.0002", dir);
		f = fopen(p, "w"); if (f) fclose(f);
		snprintf(p, sizeof(p), "%s/.l2s.other1234.0002", dir);
		f = fopen(p, "w"); if (f) fclose(f);
		snprintf(t, sizeof(t), "%s", p);
		snprintf(p, sizeof(p), "%s/.l2s.bad1234", dir); symlink(t, p);
		/* the intermediate is missing */
		snprintf(p, sizeof(p), "%s/.l2s.gone1234.0003", dir);
		f = fopen(p, "w"); if (f) fclose(f);

		/* No case without a dot: strrchr() returns NULL there and the C
		 * crashes (see name_link_count's port). */
		static const char *fi_cases[] = {".l2s.good1234.0001", ".l2s.bad1234.0002",
						 ".l2s.gone1234.0003", ".l2s.missing1234.0004"};
		for (i = 0; i < sizeof(fi_cases)/sizeof(fi_cases[0]); i++) {
			char final[PATH_MAX], intermediate[PATH_MAX];
			snprintf(final, sizeof(final), "%s/%s", dir, fi_cases[i]);
			memset(intermediate, 0, sizeof(intermediate));
			int st = find_intermediate(final, intermediate);
			printf("{\"fn\":\"find_intermediate\",\"base\":"); jstr(dir);
			printf(",\"args\":["); jstr(final);
			printf("],\"ok\":%d,\"out\":", st); jstr(st == 0 ? intermediate : NULL); printf("}\n");
		}
		/* read_intermediate on its own: a chain, a plain link, a missing one */
		{
			char target[PATH_MAX];
			snprintf(p, sizeof(p), "%s/.l2s.good1234", dir);
			int st = read_intermediate(p, target);
			printf("{\"fn\":\"read_intermediate\",\"base\":"); jstr(dir);
			printf(",\"args\":["); jstr(p);
			printf("],\"ok\":%d,\"out\":", st); jstr(st == 0 ? target : NULL); printf("}\n");
			snprintf(p, sizeof(p), "%s/.l2s.bad1234", dir);
			st = read_intermediate(p, target);
			printf("{\"fn\":\"read_intermediate\",\"base\":"); jstr(dir);
			printf(",\"args\":["); jstr(p);
			printf("],\"ok\":%d,\"out\":", st); jstr(st == 0 ? target : NULL); printf("}\n");
			snprintf(p, sizeof(p), "%s/.l2s.missing1234", dir);
			st = read_intermediate(p, target);
			printf("{\"fn\":\"read_intermediate\",\"base\":"); jstr(dir);
			printf(",\"args\":["); jstr(p);
			printf("],\"ok\":%d,\"out\":", st); jstr(st == 0 ? target : NULL); printf("}\n");
		}
	}
	/* readlink_proc on "/proc/self": only needs tracee->pid. */
	{
		Tracee t; memset(&t, 0, sizeof(t)); t.pid = getpid();
		static const struct { const char *base, *component; int comparison; } rp_cases[] = {
			{"/proc", "self", 0},          /* PATHS_ARE_EQUAL */
			{"/proc", "other", 0},
			{"/proc", "self", 1},          /* PATH1_IS_PREFIX */
			{"/proc/self", "fd", 1},
			{"/usr", "self", 3},           /* not comparable */
			{"/proc/12345", "cmdline", 1},
			{"/proc/@PID@/fd", "0", 1},
			{"/proc/@PID@/fd", "12abc", 1},
			{"/proc/@PID@/fd", "-3", 1},
			{"/proc/@PID@/fd", "abc", 1},
			{"/proc/@PID@/fd", "", 1},
			{"/proc/@PID@/fd", "99999999999999999999", 1},
			{"/proc/@PID@/fd", "7", 3},
			{"/proc/self/fd", "2", 1},
		};
		for (i = 0; i < sizeof(rp_cases)/sizeof(rp_cases[0]); i++) {
			char result[PATH_MAX];
			char base[PATH_MAX], recorded_base[PATH_MAX];
			memset(result, 'Z', sizeof(result));
			snprintf(base, sizeof(base), "%s", rp_cases[i].base);
			char *at = strstr(base, "@PID@");
			if (at) {
				char out[PATH_MAX];
				snprintf(out, sizeof(out), "%.*s%d%s", (int)(at - base), base, (int)getpid(), at + 5);
				snprintf(base, sizeof(base), "%s", out);
			}
			snprintf(recorded_base, sizeof(recorded_base), "%s", rp_cases[i].base);
			if (getenv("L2S_DEBUG")) fprintf(stderr, "base=[%s] pid_field=%d mypid=%d cmp=%d\n", base, t.pid, (int)getpid(), rp_cases[i].comparison);
			int st = readlink_proc(&t, result, base, rp_cases[i].component, rp_cases[i].comparison);
			printf("{\"fn\":\"readlink_proc\",\"pid\":%d,\"args\":[", (int)getpid());
			jstr(recorded_base); printf(","); jstr(rp_cases[i].component);
			printf(",%d],\"ok\":%d,\"out\":", rp_cases[i].comparison, st);
			jstr(st == 1 || st == 2 ? result : NULL); printf("}\n");
		}
	}
	/* readlink_proc2: the referer split at its last slash. */
	{
		Tracee t2; memset(&t2, 0, sizeof(t2)); t2.pid = getpid();
		/* /proc itself is not a strict subpath: the C asserts and aborts. */
		char ref[3][PATH_MAX];
		snprintf(ref[0], PATH_MAX, "/proc/%d/fd/2", (int)getpid());
		snprintf(ref[1], PATH_MAX, "/proc/self/fd/2");
		snprintf(ref[2], PATH_MAX, "/proc/%d/fd/", (int)getpid());
		for (i = 0; i < 3; i++) {
			char result[PATH_MAX];
			memset(result, 'Z', sizeof(result));
			ssize_t st = readlink_proc2_exported(&t2, result, ref[i]);
			printf("{\"fn\":\"readlink_proc2\",\"pid\":%d,\"args\":[", (int)getpid());
			jstr(ref[i]);
			printf("],\"ok\":%zd,\"out\":", st);
			jstr(st > 0 ? result : NULL); printf("}\n");
		}
	}
	return 0;
}
