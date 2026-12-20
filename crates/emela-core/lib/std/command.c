/* Host functions for SystemCommand on C (`@external(c, "./command.c", ...)` in command.emel), the
 * counterpart of command.mjs.
 *
 * A child is made by `emela_command_prepare`, run by `emela_command_run`, read by
 * `emela_command_error` and the like, and stopped (if it still runs) and freed by
 * `emela_command_stop`, which the handler calls in a release.
 *
 * The program is looked up here and not by `posix_spawnp`, which searches the PATH of this process
 * and not the one given to the program; see command.mjs for the rules, which are the same.
 *
 * Waiting: the pipes of the program are non-blocking and registered with the event loop, so the
 * program never blocks on one stream while the other is read, and other fibers run. The end of
 * the program is not a file descriptor, so a thread of its own waits for it with waitpid(2) and
 * writes the status to a pipe, which is registered too. (A handler of SIGCHLD would be shared with
 * the rest of the process, and pidfd and kqueue would need one path for each system.)
 *
 * The program gets a session of its own (`POSIX_SPAWN_SETSID`), as with `detached` on JS, so its
 * process group is its pid and it has no controlling terminal: a program that asks for a password
 * on the terminal fails instead of being stopped by SIGTTIN. */
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE
#else
#define _GNU_SOURCE
#endif

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "emela.h"

extern char **environ;

/* How long the group has to end after SIGTERM, in milliseconds, before it gets SIGKILL. */
#define EMELA_COMMAND_GRACE 2000
/* How often a stop looks whether the group has ended, in milliseconds. */
#define EMELA_COMMAND_TICK 10
#define EMELA_COMMAND_CHUNK 65536

/* A list of strings, ended by NULL for `posix_spawn`. */
typedef struct emela_command_list {
  char **items;
  size_t len;
  size_t cap;
} emela_command_list;

/* What the program writes to one stream. */
typedef struct emela_command_stream {
  /* The end this process reads, or -1 once closed. */
  int fd;
  uint8_t *data;
  size_t len;
  size_t cap;
} emela_command_stream;

typedef struct emela_command {
  char *program;
  char *dir;
  emela_command_list argv;
  emela_command_list env;
  size_t limit;
  /* "" or the name of the Emela error, and the message of CommandFailure (NULL for none). */
  const char *error;
  char *message;
  /* The program, 0 until it has started. */
  pid_t pid;
  /* The pipe on which the waiting thread reports the end of the program, or -1. */
  int end_fd;
  bool exited;
  int code;
  int signal;
  emela_command_stream out;
  emela_command_stream err;
  /* The standard input of the program, or -1 once closed, and what is left to write. The bytes
   * belong to the runtime and are valid until the task of the run completes. */
  int in_fd;
  const uint8_t *in;
  size_t in_len;
  /* The program is being stopped: what it writes is dropped. */
  bool stopping;
  bool killed;
  int64_t deadline;
} emela_command;

/* ---- Memory and strings ---- */

static void *emela_command_realloc(void *p, size_t n) {
  void *q = realloc(p, n == 0 ? 1 : n);
  if (q == NULL) {
    fputs("emela: out of memory\n", stderr);
    abort();
  }
  return q;
}

/* A `malloc`ed string made as by printf. */
static char *emela_command_format(const char *format, ...) {
  va_list args;
  va_start(args, format);
  int n = vsnprintf(NULL, 0, format, args);
  va_end(args);
  size_t size = n < 0 ? 1 : (size_t)n + 1;
  char *s = emela_command_realloc(NULL, size);
  s[0] = '\0';
  va_start(args, format);
  vsnprintf(s, size, format, args);
  va_end(args);
  return s;
}

static char *emela_command_copy(const char *s) {
  size_t n = strlen(s) + 1;
  return memcpy(emela_command_realloc(NULL, n), s, n);
}

/* Adds `s`, which the list then owns. */
static void emela_command_push(emela_command_list *l, char *s) {
  if (l->len + 2 > l->cap) {
    l->cap = l->cap == 0 ? 16 : l->cap * 2;
    l->items = emela_command_realloc(l->items, l->cap * sizeof(char *));
  }
  l->items[l->len++] = s;
  l->items[l->len] = NULL;
}

static void emela_command_list_free(emela_command_list *l) {
  for (size_t i = 0; i < l->len; i++) free(l->items[i]);
  free(l->items);
}

static void emela_command_fail(emela_command *c, const char *error, char *message) {
  c->error = error;
  free(c->message);
  c->message = message;
}

static void emela_command_close(int *fd) {
  if (*fd >= 0) close(*fd);
  *fd = -1;
}

static int64_t emela_command_now(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
}

/* ---- The request ---- */

void *emela_command_prepare(const char *program, bool inherit_env, int32_t limit) {
  emela_command *c = calloc(1, sizeof(emela_command));
  if (c == NULL) {
    fputs("emela: out of memory\n", stderr);
    abort();
  }
  c->program = emela_command_copy(program);
  emela_command_push(&c->argv, emela_command_copy(program));
  /* The list must end with NULL even when the environment is empty. */
  c->env.cap = 16;
  c->env.items = emela_command_realloc(NULL, c->env.cap * sizeof(char *));
  c->env.items[0] = NULL;
  if (inherit_env) {
    for (char **e = environ; e != NULL && *e != NULL; e++) {
      emela_command_push(&c->env, emela_command_copy(*e));
    }
  }
  c->limit = (size_t)limit;
  c->error = "";
  c->end_fd = c->in_fd = c->out.fd = c->err.fd = -1;
  return c;
}

void emela_command_add_arg(void *child, const char *arg) {
  emela_command *c = child;
  emela_command_push(&c->argv, emela_command_copy(arg));
}

void emela_command_set_dir(void *child, const char *dir) {
  emela_command *c = child;
  free(c->dir);
  c->dir = emela_command_copy(dir);
}

void emela_command_unset_env(void *child, const char *name) {
  emela_command *c = child;
  size_t n = strlen(name);
  size_t kept = 0;
  for (size_t i = 0; i < c->env.len; i++) {
    char *e = c->env.items[i];
    if (strncmp(e, name, n) == 0 && e[n] == '=') free(e);
    else c->env.items[kept++] = e;
  }
  c->env.len = kept;
  c->env.items[kept] = NULL;
}

void emela_command_set_env(void *child, const char *name, const char *value) {
  emela_command *c = child;
  emela_command_unset_env(child, name);
  emela_command_push(&c->env, emela_command_format("%s=%s", name, value));
}

/* ---- Looking the program up ---- */

static bool emela_command_is_file(const char *path) {
  struct stat st;
  return stat(path, &st) == 0 && S_ISREG(st.st_mode);
}

static bool emela_command_is_directory(const char *path) {
  struct stat st;
  return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

/* `path`, or `path` below `base` when it is relative (`malloc`ed). */
static char *emela_command_under(const char *base, const char *path) {
  if (path[0] == '/') return emela_command_copy(path);
  return emela_command_format("%s/%s", base, path);
}

/* The absolute path of the file to run (`malloc`ed), or NULL after leaving the error in `c`. */
static char *emela_command_locate(emela_command *c) {
  if (c->dir != NULL && !emela_command_is_directory(c->dir)) {
    emela_command_fail(
        c, "CommandFailure",
        emela_command_format("the directory `%s` does not exist or is not a directory", c->dir));
    return NULL;
  }
  char *base = getcwd(NULL, 0);
  if (base == NULL) base = emela_command_copy(".");
  if (c->dir != NULL) {
    char *dir = emela_command_under(base, c->dir);
    free(base);
    base = dir;
  }
  char *found = NULL;
  bool denied = false;
  if (strchr(c->program, '/') != NULL) {
    char *path = emela_command_under(base, c->program);
    struct stat st;
    denied = stat(path, &st) == 0;
    if (emela_command_is_file(path) && access(path, X_OK) == 0) found = path;
    else free(path);
  } else if (c->program[0] != '\0') {
    const char *entry = NULL;
    for (size_t i = 0; i < c->env.len; i++) {
      if (strncmp(c->env.items[i], "PATH=", 5) == 0) {
        entry = c->env.items[i] + 5;
        break;
      }
    }
    while (entry != NULL && found == NULL) {
      const char *end = strchr(entry, ':');
      size_t n = end == NULL ? strlen(entry) : (size_t)(end - entry);
      /* An empty entry of PATH is the directory the program runs in. */
      char *dir = n == 0 ? emela_command_copy(".") : emela_command_format("%.*s", (int)n, entry);
      char *full = emela_command_under(base, dir);
      char *path = emela_command_format("%s/%s", full, c->program);
      free(dir);
      free(full);
      /* A directory on PATH that has the name of the program is not a program. */
      bool file = emela_command_is_file(path);
      denied = denied || file;
      if (file && access(path, X_OK) == 0) found = path;
      else free(path);
      entry = end == NULL ? NULL : end + 1;
    }
  }
  free(base);
  if (found == NULL) {
    if (denied) {
      emela_command_fail(c, "CommandFailure", emela_command_copy("permission denied"));
    } else {
      emela_command_fail(c, "ProgramNotFound", NULL);
    }
  }
  return found;
}

/* ---- When a signal ends this process ---- */

/* The programs are in groups of their own, so a signal sent to the group of this process (Ctrl-C on
 * a terminal) does not reach them. The groups that run are kept here, and a signal that ends this
 * process stops them first.
 *
 * The signal handler reads the table at any moment, so a slot is one atomic store, and a block is
 * added at the end and never freed. */
#define EMELA_COMMAND_GROUPS 64
typedef struct emela_command_groups {
  _Atomic(pid_t) pids[EMELA_COMMAND_GROUPS];
  _Atomic(struct emela_command_groups *) next;
} emela_command_groups;

static emela_command_groups emela_command_running;

static const int emela_command_ending[] = {SIGINT, SIGTERM, SIGHUP};
#define EMELA_COMMAND_ENDING (sizeof emela_command_ending / sizeof emela_command_ending[0])

/* Sends `sig` to each group, or with 0 only looks. Whether one is left. */
static bool emela_command_signal_groups(int sig) {
  bool left = false;
  for (emela_command_groups *g = &emela_command_running; g != NULL; g = atomic_load(&g->next)) {
    for (size_t i = 0; i < EMELA_COMMAND_GROUPS; i++) {
      pid_t pid = atomic_load(&g->pids[i]);
      if (pid > 0 && kill(-pid, sig) == 0) left = true;
    }
  }
  return left;
}

/* Only calls functions that are safe in a signal handler. The waiting threads block the signals, so
 * they go on collecting the programs that end. */
static void emela_command_on_signal(int sig) {
  emela_command_signal_groups(SIGTERM);
  for (int waited = 0; waited < EMELA_COMMAND_GRACE && emela_command_signal_groups(0);
       waited += EMELA_COMMAND_TICK) {
    poll(NULL, 0, EMELA_COMMAND_TICK);
  }
  emela_command_signal_groups(SIGKILL);
  /* Ends this process as if there were no handler, once the handler returns. */
  signal(sig, SIG_DFL);
  raise(sig);
}

/* Blocks the signals that end this process, so that none comes between the start of a program and
 * its place in the table. */
static void emela_command_hold_signals(sigset_t *before) {
  sigset_t ending;
  sigemptyset(&ending);
  for (size_t i = 0; i < EMELA_COMMAND_ENDING; i++) sigaddset(&ending, emela_command_ending[i]);
  pthread_sigmask(SIG_BLOCK, &ending, before);
}

static void emela_command_add_group(pid_t pid) {
  static bool handled;
  if (!handled) {
    handled = true;
    for (size_t i = 0; i < EMELA_COMMAND_ENDING; i++) {
      struct sigaction sa;
      /* A signal that is ignored, as under nohup, or that has a handler stays as it is. */
      if (sigaction(emela_command_ending[i], NULL, &sa) != 0 || sa.sa_handler != SIG_DFL) continue;
      memset(&sa, 0, sizeof sa);
      sa.sa_handler = emela_command_on_signal;
      sigfillset(&sa.sa_mask);
      sigaction(emela_command_ending[i], &sa, NULL);
    }
  }
  for (emela_command_groups *g = &emela_command_running;;) {
    for (size_t i = 0; i < EMELA_COMMAND_GROUPS; i++) {
      if (atomic_load(&g->pids[i]) == 0) {
        atomic_store(&g->pids[i], pid);
        return;
      }
    }
    emela_command_groups *next = atomic_load(&g->next);
    if (next == NULL) {
      next = calloc(1, sizeof *next);
      if (next == NULL) {
        fputs("emela: out of memory\n", stderr);
        abort();
      }
      atomic_store(&g->next, next);
    }
    g = next;
  }
}

static void emela_command_remove_group(pid_t pid) {
  if (pid == 0) return;
  for (emela_command_groups *g = &emela_command_running; g != NULL; g = atomic_load(&g->next)) {
    for (size_t i = 0; i < EMELA_COMMAND_GROUPS; i++) {
      if (atomic_load(&g->pids[i]) == pid) {
        atomic_store(&g->pids[i], 0);
        return;
      }
    }
  }
}

/* ---- Starting the program ---- */

/* A pipe whose ends are closed in the programs started, and are not 0, 1 or 2: the standard
 * streams of the program are made by dup2(2), which would keep such an end closed on exec. */
static bool emela_command_pipe(int fds[2]) {
#if defined(__APPLE__)
  int r = pipe(fds);
#else
  int r = pipe2(fds, O_CLOEXEC);
#endif
  if (r != 0) {
    fds[0] = fds[1] = -1;
    return false;
  }
  for (int i = 0; i < 2; i++) {
    if (fds[i] < 3) {
      int fd = fcntl(fds[i], F_DUPFD_CLOEXEC, 3);
      int error = errno;
      close(fds[i]);
      fds[i] = fd;
      if (fd < 0) {
        emela_command_close(&fds[0]);
        emela_command_close(&fds[1]);
        errno = error;
        return false;
      }
    } else {
      fcntl(fds[i], F_SETFD, FD_CLOEXEC);
    }
  }
  return true;
}

static void emela_command_nonblocking(int fd) {
  fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK);
}

/* What the waiting thread gets, and what it writes to `fd`. */
typedef struct emela_command_waiter {
  pid_t pid;
  int fd;
} emela_command_waiter;

typedef struct emela_command_end {
  int status;
  /* The errno of a failed waitpid, or 0. */
  int error;
} emela_command_end;

static void *emela_command_wait(void *arg) {
  emela_command_waiter w = *(emela_command_waiter *)arg;
  free(arg);
  emela_command_end end = {0, 0};
  pid_t r;
  do {
    r = waitpid(w.pid, &end.status, 0);
  } while (r < 0 && errno == EINTR);
  if (r < 0) end.error = errno;
  ssize_t n;
  do {
    n = write(w.fd, &end, sizeof end);
  } while (n < 0 && errno == EINTR);
  close(w.fd);
  return NULL;
}

/* Starts the waiting thread, which closes `fd`. Returns an errno. */
static int emela_command_start_waiter(pid_t pid, int fd) {
  emela_command_waiter *w = emela_command_realloc(NULL, sizeof *w);
  w->pid = pid;
  w->fd = fd;
  pthread_attr_t attr;
  pthread_attr_init(&attr);
  pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
  /* Signals go to the threads of the program, not to this one. */
  sigset_t all, before;
  sigfillset(&all);
  pthread_sigmask(SIG_SETMASK, &all, &before);
  pthread_t thread;
  int error = pthread_create(&thread, &attr, emela_command_wait, w);
  pthread_sigmask(SIG_SETMASK, &before, NULL);
  pthread_attr_destroy(&attr);
  if (error != 0) free(w);
  return error;
}

/* Starts `file`. Returns an errno. */
static int emela_command_spawn(emela_command *c, const char *file, int in, int out, int err) {
  posix_spawn_file_actions_t actions;
  posix_spawnattr_t attr;
  int error = posix_spawn_file_actions_init(&actions);
  if (error != 0) return error;
  error = posix_spawnattr_init(&attr);
  if (error != 0) {
    posix_spawn_file_actions_destroy(&actions);
    return error;
  }
  /* The runtime ignores SIGPIPE, which the program must not inherit. */
  sigset_t defaults, none;
  sigemptyset(&defaults);
  for (int s = 1; s < 32; s++) {
    if (s != SIGKILL && s != SIGSTOP) sigaddset(&defaults, s);
  }
  sigemptyset(&none);
  short flags = POSIX_SPAWN_SETSID | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK;
#if defined(__APPLE__)
  flags |= POSIX_SPAWN_CLOEXEC_DEFAULT;
#endif
  if (error == 0) error = posix_spawnattr_setsigdefault(&attr, &defaults);
  if (error == 0) error = posix_spawnattr_setsigmask(&attr, &none);
  if (error == 0) error = posix_spawnattr_setflags(&attr, flags);
  if (error == 0) error = posix_spawn_file_actions_adddup2(&actions, in, 0);
  if (error == 0) error = posix_spawn_file_actions_adddup2(&actions, out, 1);
  if (error == 0) error = posix_spawn_file_actions_adddup2(&actions, err, 2);
  if (error == 0 && c->dir != NULL) {
    error = posix_spawn_file_actions_addchdir_np(&actions, c->dir);
  }
  pid_t pid = 0;
  if (error == 0) error = posix_spawn(&pid, file, &actions, &attr, c->argv.items, c->env.items);
  if (error == 0) c->pid = pid;
  posix_spawnattr_destroy(&attr);
  posix_spawn_file_actions_destroy(&actions);
  return error;
}

static bool emela_command_start(emela_command *c) {
  char *file = emela_command_locate(c);
  if (file == NULL) return false;
  /* With SIGCHLD ignored (inherited from the parent), the system would collect the program before
   * waitpid sees its status. */
  struct sigaction sa;
  if (sigaction(SIGCHLD, NULL, &sa) == 0 && sa.sa_handler == SIG_IGN) signal(SIGCHLD, SIG_DFL);
  int in[2] = {-1, -1}, out[2] = {-1, -1}, err[2] = {-1, -1}, end[2] = {-1, -1};
  int error = 0;
  if (!emela_command_pipe(in) || !emela_command_pipe(out) || !emela_command_pipe(err) ||
      !emela_command_pipe(end)) {
    error = errno;
  }
  if (error == 0) {
    sigset_t before;
    emela_command_hold_signals(&before);
    error = emela_command_spawn(c, file, in[0], out[1], err[1]);
    if (error == 0) emela_command_add_group(c->pid);
    pthread_sigmask(SIG_SETMASK, &before, NULL);
  }
  if (error == 0) {
    error = emela_command_start_waiter(c->pid, end[1]);
    if (error == 0) {
      end[1] = -1;
    } else {
      /* Nothing could wait for the program. */
      kill(-c->pid, SIGKILL);
      while (waitpid(c->pid, NULL, 0) < 0 && errno == EINTR) {
      }
      emela_command_remove_group(c->pid);
      c->pid = 0;
    }
  }
  emela_command_close(&in[0]);
  emela_command_close(&out[1]);
  emela_command_close(&err[1]);
  if (error != 0) {
    emela_command_close(&in[1]);
    emela_command_close(&out[0]);
    emela_command_close(&err[0]);
    emela_command_close(&end[0]);
    emela_command_close(&end[1]);
    emela_command_fail(c, "CommandFailure",
                       emela_command_format("cannot start `%s`: %s", file, strerror(error)));
    free(file);
    return false;
  }
  free(file);
  emela_command_nonblocking(in[1]);
  emela_command_nonblocking(out[0]);
  emela_command_nonblocking(err[0]);
  c->in_fd = in[1];
  c->out.fd = out[0];
  c->err.fd = err[0];
  c->end_fd = end[0];
  return true;
}

/* ---- Waiting ---- */

/* Takes the status that the waiting thread has written. */
static void emela_command_take_end(emela_command *c) {
  emela_command_end end;
  ssize_t n;
  do {
    n = read(c->end_fd, &end, sizeof end);
  } while (n < 0 && errno == EINTR);
  emela_command_close(&c->end_fd);
  c->exited = true;
  if (n != (ssize_t)sizeof end || end.error != 0) {
    if (c->error[0] == '\0') {
      emela_command_fail(c, "CommandFailure",
                         emela_command_format("cannot wait for `%s`: %s", c->program,
                                              n == (ssize_t)sizeof end ? strerror(end.error) : "no status"));
    }
  } else if (WIFSIGNALED(end.status)) {
    c->signal = WTERMSIG(end.status);
  } else {
    c->code = WEXITSTATUS(end.status);
  }
}

/* Reads what the stream has once. Closes it at its end. */
static void emela_command_read(emela_command *c, emela_command_stream *s) {
  static uint8_t dropped[EMELA_COMMAND_CHUNK];
  uint8_t *to = dropped;
  if (!c->stopping) {
    if (s->cap - s->len < EMELA_COMMAND_CHUNK) {
      s->cap = s->cap * 2 + EMELA_COMMAND_CHUNK;
      s->data = emela_command_realloc(s->data, s->cap);
    }
    to = s->data + s->len;
  }
  ssize_t n;
  do {
    n = read(s->fd, to, EMELA_COMMAND_CHUNK);
  } while (n < 0 && errno == EINTR);
  if (n > 0) {
    if (!c->stopping) s->len += (size_t)n;
  } else if (n == 0 || (errno != EAGAIN && errno != EWOULDBLOCK)) {
    emela_command_close(&s->fd);
  }
}

/* The run is over: ends its task. The bytes of the standard input are not valid afterwards. */
static void emela_command_finish_run(emela_command *c, em_task *task) {
  emela_command_close(&c->in_fd);
  c->in = NULL;
  c->in_len = 0;
  em_complete_unit(task);
}

static void emela_command_on_out(em_task *task, void *ctx);
static void emela_command_on_err(em_task *task, void *ctx);
static void emela_command_on_stop_out(em_task *task, void *ctx);
static void emela_command_on_stop_err(em_task *task, void *ctx);

static void emela_command_look(emela_command *c, em_task *task) {
  if (c->error[0] != '\0' || (c->exited && c->out.fd < 0 && c->err.fd < 0)) {
    emela_command_finish_run(c, task);
  }
}

static void emela_command_on_stream(emela_command *c, emela_command_stream *s, em_task *task,
                                    em_callback again) {
  emela_command_read(c, s);
  if (s->len > c->limit) emela_command_fail(c, "OutputTooLarge", NULL);
  else if (s->fd >= 0) em_on_readable(s->fd, task, again, c);
  emela_command_look(c, task);
}

static void emela_command_on_out(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_on_stream(c, &c->out, task, emela_command_on_out);
}

static void emela_command_on_err(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_on_stream(c, &c->err, task, emela_command_on_err);
}

static void emela_command_on_end(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_take_end(c);
  emela_command_look(c, task);
}

/* Writes what the pipe takes. A program may end or close its standard input before it has read
 * all of it (EPIPE): the rest is dropped. */
static void emela_command_on_in(em_task *task, void *ctx) {
  emela_command *c = ctx;
  while (c->in_len > 0) {
    size_t size = c->in_len < EMELA_COMMAND_CHUNK ? c->in_len : EMELA_COMMAND_CHUNK;
    ssize_t n = write(c->in_fd, c->in, size);
    if (n < 0) {
      if (errno == EINTR) continue;
      if (errno == EAGAIN || errno == EWOULDBLOCK) {
        em_on_writable(c->in_fd, task, emela_command_on_in, c);
        return;
      }
      break;
    }
    c->in += n;
    c->in_len -= (size_t)n;
  }
  emela_command_close(&c->in_fd);
}

/* The waiting fiber was interrupted. The release of the handler stops the program. */
static void emela_command_on_cancel(em_task *task, void *ctx) { emela_command_finish_run(ctx, task); }

void emela_command_run(void *child, const uint8_t *data, size_t len, em_task *task) {
  emela_command *c = child;
  if (!emela_command_start(c)) {
    em_complete_unit(task);
    return;
  }
  c->in = data;
  c->in_len = len;
  em_on_readable(c->end_fd, task, emela_command_on_end, c);
  em_on_readable(c->out.fd, task, emela_command_on_out, c);
  em_on_readable(c->err.fd, task, emela_command_on_err, c);
  emela_command_on_in(task, c);
  em_on_cancel(task, emela_command_on_cancel, c);
}

/* ---- Stopping ---- */

static void emela_command_free(emela_command *c) {
  emela_command_remove_group(c->pid);
  emela_command_close(&c->in_fd);
  emela_command_close(&c->out.fd);
  emela_command_close(&c->err.fd);
  emela_command_close(&c->end_fd);
  free(c->out.data);
  free(c->err.data);
  emela_command_list_free(&c->argv);
  emela_command_list_free(&c->env);
  free(c->program);
  free(c->dir);
  free(c->message);
  free(c);
}

static void emela_command_kill(emela_command *c) {
  c->killed = true;
  kill(-c->pid, SIGKILL);
}

/* Ends the stop once the program, and what is left of its group, have ended. On macOS kill(2)
 * fails with EPERM when only processes that have ended and were not collected are left. */
static bool emela_command_stopped(emela_command *c, em_task *task) {
  if (!c->exited || (!c->killed && kill(-c->pid, 0) == 0)) return false;
  emela_command_free(c);
  em_complete_unit(task);
  return true;
}

/* Still reads, so that a program that is being stopped does not block on its output. */
static void emela_command_on_stop_out(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_read(c, &c->out);
  if (c->out.fd >= 0) em_on_readable(c->out.fd, task, emela_command_on_stop_out, c);
}

static void emela_command_on_stop_err(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_read(c, &c->err);
  if (c->err.fd >= 0) em_on_readable(c->err.fd, task, emela_command_on_stop_err, c);
}

static void emela_command_on_stop_end(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_take_end(c);
  emela_command_stopped(c, task);
}

static void emela_command_on_tick(em_task *task, void *ctx) {
  emela_command *c = ctx;
  if (!c->killed && emela_command_now() >= c->deadline) emela_command_kill(c);
  if (!emela_command_stopped(c, task)) {
    em_after(EMELA_COMMAND_TICK, task, emela_command_on_tick, c);
  }
}

/* The launch ends, so the event loop does not run any more: ends the group at once. */
static void emela_command_on_stop_cancel(em_task *task, void *ctx) {
  emela_command *c = ctx;
  emela_command_kill(c);
  if (!c->exited) emela_command_take_end(c);
  emela_command_stopped(c, task);
}

void emela_command_stop(void *child, em_task *task) {
  emela_command *c = child;
  bool running = c->pid != 0 && (!c->exited || c->out.fd >= 0 || c->err.fd >= 0);
  if (!running) {
    emela_command_free(c);
    em_complete_unit(task);
    return;
  }
  c->stopping = true;
  c->deadline = emela_command_now() + EMELA_COMMAND_GRACE;
  kill(-c->pid, SIGTERM);
  if (c->end_fd >= 0) em_on_readable(c->end_fd, task, emela_command_on_stop_end, c);
  if (c->out.fd >= 0) em_on_readable(c->out.fd, task, emela_command_on_stop_out, c);
  if (c->err.fd >= 0) em_on_readable(c->err.fd, task, emela_command_on_stop_err, c);
  em_after(EMELA_COMMAND_TICK, task, emela_command_on_tick, c);
  em_on_cancel(task, emela_command_on_stop_cancel, c);
}

/* ---- The result ---- */

char *emela_command_error(void *child) {
  return emela_command_copy(((emela_command *)child)->error);
}

char *emela_command_message(void *child) {
  const char *message = ((emela_command *)child)->message;
  return emela_command_copy(message != NULL ? message : "");
}

int32_t emela_command_signal(void *child) { return ((emela_command *)child)->signal; }

int32_t emela_command_exit_code(void *child) { return ((emela_command *)child)->code; }

/* Hands the bytes of the stream over to the runtime, which frees them. */
static em_bytes emela_command_take(emela_command_stream *s) {
  em_bytes bytes = {s->data, s->len};
  if (s->len == 0) {
    free(s->data);
    bytes.data = NULL;
  }
  s->data = NULL;
  s->len = s->cap = 0;
  return bytes;
}

em_bytes emela_command_stdout(void *child) { return emela_command_take(&((emela_command *)child)->out); }

em_bytes emela_command_stderr(void *child) { return emela_command_take(&((emela_command *)child)->err); }
