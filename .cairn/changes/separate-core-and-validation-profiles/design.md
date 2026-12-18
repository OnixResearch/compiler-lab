# Separate core and validation profiles

## Decisions

Use one release target, lockfile, compiler, job count, and strip policy. Prefetch sources once. Disable compiler caches and incremental builds. Use an empty target directory per sample. Report three samples and their median.

## Rejected Alternatives

A lockfile package count includes inactive dependencies. Count resolved package IDs for each build instead.

## Verification

Compare before and after on the same host. Exercise old bundles and the optional command inventory.

## Risks and Limits

A smaller executable alone does not show a cheaper build.
