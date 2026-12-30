#include <sys/stat.h>
#include <unistd.h>

/* Exits with the set of the standard streams that are `/dev/null`; standard input is the lowest bit. */
void exit_with_null_streams(void);
void exit_with_null_streams(void) {
  struct stat null, stream;
  int set = 0;
  if (stat("/dev/null", &null) != 0) _exit(100);
  for (int fd = STDIN_FILENO; fd <= STDERR_FILENO; fd++) {
    if (fstat(fd, &stream) != 0) _exit(101);
    if (stream.st_rdev == null.st_rdev) set |= 1 << fd;
  }
  _exit(set);
}
