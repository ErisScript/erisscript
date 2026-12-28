#ifndef ERIS_POSIX_PROTO_H
#define ERIS_POSIX_PROTO_H
/* Non-variadic flat-pointer prototypes for libc symbols skipped by c_header. */
int pipe(int *fds);
int execvp(const char *file, char **argv);
int fcntl(int fd, int cmd, int arg);
#endif
