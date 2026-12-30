// Prints a mark for each check of a test and goes on, where assert would stop at the first that fails.
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#undef assert

static int checks_failed;

static void check_mark(int good, const char *what) {
    checks_failed += !good;
    printf("[%s] %s\n", good ? "pass" : "fail", what);
    fflush(stdout);
}

__attribute__((destructor)) static void check_end(void) {
    if (checks_failed) _Exit(1);
}

#define assert(...) check_mark(!!(__VA_ARGS__), #__VA_ARGS__)
