/* catch_hook.fault.c — fascon_plat_fault_recovered の強いシンボル（エラーの計数の例） / a strong fascon_plat_fault_recovered
 * (an example of error counting). fascon run builds <name>.fault.c along with the program */
#include <stdio.h>
#include <stdlib.h>
#include "fascon2_rt.h"

static unsigned long recoveries, slots;
static unsigned flags_seen;
static long long last_err;
static const char *last_site = "";

static void report(void) {
    printf("hook: %lu recoveries, %lu bump slots rolled back, flags %u, last err %lld at %s\n", recoveries, slots, flags_seen, last_err, last_site);
}

void fascon_plat_fault_recovered(const fascon_fault_recovery_t *info) {
    if (recoveries++ == 0u) atexit(report);
    if (info->size < sizeof *info) return;
    slots += info->bump_slots;
    flags_seen |= info->flags;
    last_err = (long long)info->err;
    last_site = info->site;
}
