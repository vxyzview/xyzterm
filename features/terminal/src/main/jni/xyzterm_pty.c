/*
 * xyzterm PTY bridge.
 *
 * Owns PTY creation and master-fd I/O for TerminalSession. Replaces the
 * previously vendored Termux terminal-emulator JNI layer.
 */
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <jni.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

static void free_string_array(char **array, jsize size) {
    if (!array) return;
    for (jsize i = 0; i < size; i++) free(array[i]);
    free(array);
}

static char **copy_string_array(JNIEnv *env, jobjectArray array, jsize *out_size) {
    *out_size = 0;
    if (!array) return NULL;
    jsize size = (*env)->GetArrayLength(env, array);
    char **out = calloc((size_t) size + 1u, sizeof(char *));
    if (!out) return NULL;
    for (jsize i = 0; i < size; i++) {
        jstring item = (jstring) (*env)->GetObjectArrayElement(env, array, i);
        if (!item) {
            out[i] = strdup("");
            if (!out[i]) {
                free_string_array(out, size);
                return NULL;
            }
            continue;
        }
        const char *utf = (*env)->GetStringUTFChars(env, item, NULL);
        if (!utf) {
            (*env)->DeleteLocalRef(env, item);
            free_string_array(out, size);
            return NULL;
        }
        out[i] = strdup(utf);
        (*env)->ReleaseStringUTFChars(env, item, utf);
        (*env)->DeleteLocalRef(env, item);
        if (!out[i]) {
            free_string_array(out, size);
            return NULL;
        }
    }
    out[size] = NULL;
    *out_size = size;
    return out;
}

JNIEXPORT jint JNICALL Java_com_xyzterm_terminal_blood_Pty_createSubprocess(
        JNIEnv *env,
        jclass clazz,
        jobjectArray argvArray,
        jobjectArray envArray,
        jstring cwdString,
        jintArray pidOut,
        jint rows,
        jint cols) {
    (void) clazz;
    if (!argvArray || !pidOut) return -1;

    jsize argc = 0;
    jsize envc = 0;
    char **argv = copy_string_array(env, argvArray, &argc);
    if (!argv || argc < 1) {
        free_string_array(argv, argc);
        return -1;
    }
    char **envp = copy_string_array(env, envArray, &envc);
    const char *cwd = NULL;
    if (cwdString) cwd = (*env)->GetStringUTFChars(env, cwdString, NULL);

    int ptm = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC);
    if (ptm < 0) goto fail;

    if (grantpt(ptm) != 0 || unlockpt(ptm) != 0) {
        close(ptm);
        ptm = -1;
        goto fail;
    }

    const char *slave_name = ptsname(ptm);
    if (!slave_name) {
        close(ptm);
        ptm = -1;
        goto fail;
    }

    int pts = open(slave_name, O_RDWR | O_NOCTTY);
    if (pts < 0) {
        close(ptm);
        ptm = -1;
        goto fail;
    }

    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_row = (unsigned short) (rows > 0 ? rows : 24);
    ws.ws_col = (unsigned short) (cols > 0 ? cols : 80);
    ioctl(ptm, TIOCSWINSZ, &ws);

    pid_t pid = fork();
    if (pid < 0) {
        close(pts);
        close(ptm);
        ptm = -1;
        goto fail;
    }
    if (pid == 0) {
        setsid();
        ioctl(pts, TIOCSCTTY, 0);
        dup2(pts, STDIN_FILENO);
        dup2(pts, STDOUT_FILENO);
        dup2(pts, STDERR_FILENO);
        if (pts > 2) close(pts);
        close(ptm);
        for (int fd = 3; fd < 1024; fd++) close(fd);
        if (cwd && cwd[0]) chdir(cwd);
        if (envp) {
            execve(argv[0], argv, envp);
        } else {
            execv(argv[0], argv);
        }
        _exit(127);
    }

    close(pts);
    jint pid_value = (jint) pid;
    (*env)->SetIntArrayRegion(env, pidOut, 0, 1, &pid_value);

fail:
    if (cwd) (*env)->ReleaseStringUTFChars(env, cwdString, cwd);
    free_string_array(argv, argc);
    free_string_array(envp, envc);
    return ptm;
}

JNIEXPORT void JNICALL Java_com_xyzterm_terminal_blood_Pty_setPtyWindowSize(
        JNIEnv *env, jclass clazz, jint fd, jint rows, jint cols, jint cellWidth, jint cellHeight) {
    (void) env;
    (void) clazz;
    struct winsize sz;
    memset(&sz, 0, sizeof(sz));
    sz.ws_row = (unsigned short) rows;
    sz.ws_col = (unsigned short) cols;
    sz.ws_xpixel = (unsigned short) (cols * cellWidth);
    sz.ws_ypixel = (unsigned short) (rows * cellHeight);
    ioctl(fd, TIOCSWINSZ, &sz);
}

JNIEXPORT void JNICALL Java_com_xyzterm_terminal_blood_Pty_setPtyUTF8Mode(
        JNIEnv *env, jclass clazz, jint fd) {
    (void) env;
    (void) clazz;
    struct termios tios;
    if (tcgetattr(fd, &tios) != 0) return;
    if ((tios.c_iflag & IUTF8) == 0) {
        tios.c_iflag |= IUTF8;
        tcsetattr(fd, TCSANOW, &tios);
    }
}

JNIEXPORT jint JNICALL Java_com_xyzterm_terminal_blood_Pty_waitFor(
        JNIEnv *env, jclass clazz, jint pid) {
    (void) env;
    (void) clazz;
    int status = 0;
    pid_t rc;
    do {
        rc = waitpid((pid_t) pid, &status, 0);
    } while (rc < 0 && errno == EINTR);
    if (rc < 0) return 0;
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return -WTERMSIG(status);
    return 0;
}

JNIEXPORT void JNICALL Java_com_xyzterm_terminal_blood_Pty_close(
        JNIEnv *env, jclass clazz, jint fd) {
    (void) env;
    (void) clazz;
    if (fd >= 0) close(fd);
}

JNIEXPORT jint JNICALL Java_com_xyzterm_terminal_blood_Pty_read(
        JNIEnv *env, jclass clazz, jint fd, jbyteArray buffer, jint offset, jint length) {
    (void) clazz;
    if (fd < 0 || !buffer || offset < 0 || length <= 0) return -1;
    jsize array_len = (*env)->GetArrayLength(env, buffer);
    if (offset >= array_len) return 0;
    if (length > array_len - offset) length = array_len - offset;
    if (length > 4096) length = 4096;

    unsigned char temp[4096];
    ssize_t n;
    do {
        n = read(fd, temp, (size_t) length);
    } while (n < 0 && errno == EINTR);
    if (n <= 0) return -1;
    (*env)->SetByteArrayRegion(env, buffer, offset, (jsize) n, (const jbyte *) temp);
    return (jint) n;
}

JNIEXPORT jint JNICALL Java_com_xyzterm_terminal_blood_Pty_write(
        JNIEnv *env, jclass clazz, jint fd, jbyteArray buffer, jint offset, jint length) {
    (void) clazz;
    if (fd < 0 || !buffer || offset < 0 || length <= 0) return -1;
    jsize array_len = (*env)->GetArrayLength(env, buffer);
    if (offset >= array_len) return 0;
    if (length > array_len - offset) length = array_len - offset;

    jbyte *bytes = (*env)->GetByteArrayElements(env, buffer, NULL);
    if (!bytes) return -1;
    ssize_t n;
    do {
        n = write(fd, bytes + offset, (size_t) length);
    } while (n < 0 && errno == EINTR);
    (*env)->ReleaseByteArrayElements(env, buffer, bytes, JNI_ABORT);
    return (jint) n;
}

JNIEXPORT jint JNICALL Java_com_xyzterm_terminal_blood_Pty_sendSignal(
        JNIEnv *env, jclass clazz, jint pid, jint signalNumber) {
    (void) env;
    (void) clazz;
    if (pid <= 0) return -1;
    return kill((pid_t) pid, signalNumber);
}
