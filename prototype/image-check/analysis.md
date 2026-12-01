## Corpus

| app | group | pairs |
|---|---|---|
| term | different | 45 |
| term | loading | 50 |
| term | minor-shift | 20 |
| term | minor-text | 20 |
| term | same | 30 |
| web | different | 54 |
| web | hover | 12 |
| web | loading | 66 |
| web | minor-shift | 30 |
| web | minor-text | 24 |
| web | same | 24 |

Left out as blind (the two crops are byte-identical although the pair was labelled different or loading):

## Best tolerance per method

Match means distance <= tolerance. Error rates are false-mismatch for same, hover, minor-text, minor-shift and false-match for different, loading. Balanced tolerance minimises same + 0.5*minor-text + 0.5*minor-shift + different + loading (hover is reported, not scored; ties go to the smallest tolerance). Strict tolerance is the largest with no false match at all.

| method | unit | balanced tol | same | hover | minor-text | minor-shift | different | loading | strict tol | strict: same | strict: hover | strict: minor-text | strict: minor-shift | ns/compare |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| exact bytes | 0/1 | 0.0000 | 13.0% | 58.3% | 88.6% | 96.0% | 0.0% | 0.0% | 0.0000 | 13.0% | 58.3% | 88.6% | 96.0% | 198 |
| pixels differing by >0 | fraction of 4096 | 0.0454 | 0.0% | 50.0% | 2.3% | 96.0% | 0.0% | 0.0% | 0.0454 | 0.0% | 50.0% | 2.3% | 96.0% | 4851 |
| pixels differing by >2 | fraction of 4096 | 0.0430 | 0.0% | 50.0% | 2.3% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 4873 |
| pixels differing by >4 | fraction of 4096 | 0.0408 | 0.0% | 50.0% | 2.3% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 4931 |
| pixels differing by >8 | fraction of 4096 | 0.0381 | 0.0% | 50.0% | 2.3% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 4954 |
| pixels differing by >16 | fraction of 4096 | 0.0366 | 0.0% | 33.3% | 2.3% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 5108 |
| pixels differing by >24 | fraction of 4096 | 0.0332 | 0.0% | 33.3% | 2.3% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 5196 |
| pixels differing by >32 | fraction of 4096 | 0.0322 | 0.0% | 33.3% | 2.3% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 5211 |
| pixels differing by >48 | fraction of 4096 | 0.0217 | 0.0% | 33.3% | 4.5% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 5244 |
| pixels differing by >64 | fraction of 4096 | 0.0188 | 0.0% | 33.3% | 4.5% | 96.0% | 2.0% | 0.0% | none | - | - | - | - | 5276 |
| mean abs diff | 0..255 | 4.1729 | 0.0% | 33.3% | 2.3% | 96.0% | 4.0% | 0.0% | 0.0000 | 13.0% | 58.3% | 88.6% | 96.0% | 1936 |
| dHash 8x8 (64 bits) | bits | 9.0000 | 0.0% | 0.0% | 0.0% | 0.0% | 21.2% | 0.0% | none | - | - | - | - | 7489 |
| dHash 16x16 (256 bits) | bits | 32.0000 | 0.0% | 0.0% | 0.0% | 8.0% | 23.2% | 0.0% | none | - | - | - | - | 9002 |
| pixels >0, best of +-2 px shift | fraction of 3600 | 0.0489 | 0.0% | 50.0% | 2.3% | 0.0% | 0.0% | 0.0% | 0.0489 | 0.0% | 50.0% | 2.3% | 0.0% | 82611 |
| pixels >4, best of +-2 px shift | fraction of 3600 | 0.0436 | 0.0% | 50.0% | 2.3% | 0.0% | 2.0% | 0.0% | none | - | - | - | - | 85248 |
| pixels >8, best of +-2 px shift | fraction of 3600 | 0.0408 | 0.0% | 50.0% | 2.3% | 0.0% | 2.0% | 0.0% | none | - | - | - | - | 86268 |
| pixels >16, best of +-2 px shift | fraction of 3600 | 0.0392 | 0.0% | 33.3% | 2.3% | 0.0% | 2.0% | 0.0% | none | - | - | - | - | 90218 |
| pixels >32, best of +-2 px shift | fraction of 3600 | 0.0342 | 0.0% | 33.3% | 2.3% | 0.0% | 2.0% | 0.0% | none | - | - | - | - | 94262 |
| mean abs diff, best of +-2 px shift | 0..255 | 4.3642 | 0.0% | 33.3% | 2.3% | 0.0% | 4.0% | 0.0% | 0.0000 | 13.0% | 58.3% | 75.0% | 0.0% | 35038 |
| NCC, +-2 px shift | 1-ncc | 0.1018 | 7.4% | 16.7% | 4.5% | 0.0% | 4.0% | 0.0% | 0.0000 | 13.0% | 58.3% | 75.0% | 0.0% | 73049 |

## Distance spread per group (min / median / max)

| method | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| exact bytes | 0.000 / 0.000 / 1.000 | 0.000 / 1.000 / 1.000 | 0.000 / 1.000 / 1.000 | 0.000 / 1.000 / 1.000 | 1.000 / 1.000 / 1.000 | 1.000 / 1.000 / 1.000 |
| pixels differing by >0 | 0.000 / 0.000 / 0.022 | 0.000 / 0.111 / 0.550 | 0.000 / 0.017 / 0.090 | 0.000 / 0.158 / 0.293 | 0.049 / 0.248 / 1.000 | 0.101 / 0.275 / 0.739 |
| pixels differing by >2 | 0.000 / 0.000 / 0.022 | 0.000 / 0.110 / 0.545 | 0.000 / 0.016 / 0.084 | 0.000 / 0.154 / 0.289 | 0.000 / 0.248 / 1.000 | 0.098 / 0.274 / 0.739 |
| pixels differing by >4 | 0.000 / 0.000 / 0.022 | 0.000 / 0.109 / 0.542 | 0.000 / 0.015 / 0.072 | 0.000 / 0.151 / 0.284 | 0.000 / 0.244 / 1.000 | 0.095 / 0.268 / 0.738 |
| pixels differing by >8 | 0.000 / 0.000 / 0.021 | 0.000 / 0.107 / 0.537 | 0.000 / 0.014 / 0.065 | 0.000 / 0.141 / 0.277 | 0.000 / 0.238 / 1.000 | 0.087 / 0.260 / 0.727 |
| pixels differing by >16 | 0.000 / 0.000 / 0.021 | 0.000 / 0.000 / 0.524 | 0.000 / 0.011 / 0.057 | 0.000 / 0.134 / 0.263 | 0.000 / 0.166 / 1.000 | 0.086 / 0.143 / 0.684 |
| pixels differing by >24 | 0.000 / 0.000 / 0.021 | 0.000 / 0.000 / 0.517 | 0.000 / 0.010 / 0.050 | 0.000 / 0.124 / 0.251 | 0.000 / 0.158 / 0.997 | 0.083 / 0.131 / 0.611 |
| pixels differing by >32 | 0.000 / 0.000 / 0.020 | 0.000 / 0.000 / 0.507 | 0.000 / 0.009 / 0.048 | 0.000 / 0.115 / 0.236 | 0.000 / 0.152 / 0.994 | 0.080 / 0.122 / 0.558 |
| pixels differing by >48 | 0.000 / 0.000 / 0.019 | 0.000 / 0.000 / 0.496 | 0.000 / 0.007 / 0.045 | 0.000 / 0.102 / 0.207 | 0.000 / 0.136 / 0.990 | 0.075 / 0.099 / 0.538 |
| pixels differing by >64 | 0.000 / 0.000 / 0.018 | 0.000 / 0.000 / 0.485 | 0.000 / 0.006 / 0.042 | 0.000 / 0.078 / 0.177 | 0.000 / 0.122 / 0.986 | 0.073 / 0.092 / 0.529 |
| mean abs diff | 0.000 / 0.000 / 3.564 | 0.000 / 1.756 / 25.868 | 0.000 / 0.949 / 6.726 | 0.000 / 11.648 / 27.897 | 0.025 / 20.570 / 196.211 | 11.021 / 15.606 / 72.434 |
| dHash 8x8 (64 bits) | 0.000 / 0.000 / 2.000 | 0.000 / 0.000 / 6.000 | 0.000 / 0.000 / 8.000 | 0.000 / 5.000 / 9.000 | 0.000 / 18.000 / 49.000 | 10.000 / 18.000 / 27.000 |
| dHash 16x16 (256 bits) | 0.000 / 0.000 / 5.000 | 0.000 / 0.000 / 23.000 | 0.000 / 3.000 / 31.000 | 0.000 / 19.000 / 37.000 | 0.000 / 59.000 / 195.000 | 41.000 / 51.000 / 112.000 |
| pixels >0, best of +-2 px shift | 0.000 / 0.000 / 0.025 | 0.000 / 0.117 / 0.588 | 0.000 / 0.014 / 0.098 | 0.000 / 0.000 / 0.000 | 0.052 / 0.260 / 1.000 | 0.110 / 0.289 / 0.773 |
| pixels >4, best of +-2 px shift | 0.000 / 0.000 / 0.025 | 0.000 / 0.116 / 0.579 | 0.000 / 0.013 / 0.078 | 0.000 / 0.000 / 0.000 | 0.000 / 0.256 / 1.000 | 0.103 / 0.281 / 0.773 |
| pixels >8, best of +-2 px shift | 0.000 / 0.000 / 0.024 | 0.000 / 0.113 / 0.574 | 0.000 / 0.012 / 0.071 | 0.000 / 0.000 / 0.000 | 0.000 / 0.242 / 1.000 | 0.095 / 0.274 / 0.760 |
| pixels >16, best of +-2 px shift | 0.000 / 0.000 / 0.024 | 0.000 / 0.000 / 0.561 | 0.000 / 0.009 / 0.062 | 0.000 / 0.000 / 0.000 | 0.000 / 0.168 / 0.999 | 0.093 / 0.150 / 0.721 |
| pixels >32, best of +-2 px shift | 0.000 / 0.000 / 0.022 | 0.000 / 0.000 / 0.542 | 0.000 / 0.007 / 0.053 | 0.000 / 0.000 / 0.000 | 0.000 / 0.149 / 0.993 | 0.086 / 0.119 / 0.595 |
| mean abs diff, best of +-2 px shift | 0.000 / 0.000 / 4.055 | 0.000 / 1.863 / 27.688 | 0.000 / 0.736 / 7.356 | 0.000 / 0.000 / 0.000 | 0.027 / 20.068 / 187.745 | 11.934 / 15.654 / 77.379 |
| NCC, +-2 px shift | 0.000 / 0.000 / 0.284 | 0.000 / 0.000 / 0.135 | 0.000 / 0.018 / 0.153 | 0.000 / 0.000 / 0.000 | 0.000 / 0.816 / 1.423 | 0.229 / 0.897 / 1.000 |

## Breakdown at the balanced tolerance, three lowest-cost methods and exact bytes

### pixels >0, best of +-2 px shift (tol 0.0489)

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 50.0% | 0.0% | 0.0% | 0.0% | 0.0% |
| term | 0.0% | 0.0% | 5.0% | 0.0% | 0.0% | 0.0% |

| class/kind | pairs | wrong |
|---|---|---|
| different/label | 11 | 0 (0.0%) |
| different/moved | 55 | 0 (0.0%) |
| different/page | 33 | 0 (0.0%) |
| loading/partial | 60 | 0 (0.0%) |
| loading/skeleton | 36 | 0 (0.0%) |
| loading/spinner | 20 | 0 (0.0%) |
| minor/shift | 50 | 0 (0.0%) |
| minor/text | 44 | 1 (2.3%) |
| same/hover-off | 11 | 3 (27.3%) |
| same/hover-on | 11 | 3 (27.3%) |
| same/redraw | 10 | 0 (0.0%) |
| same/reload | 12 | 0 (0.0%) |
| same/time | 22 | 0 (0.0%) |

Misjudged pairs (group, app, id, target, note, distance):

- minor-text term minor-018 target 2 (digits-4) d=0.0978

### pixels >4, best of +-2 px shift (tol 0.0436)

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 50.0% | 0.0% | 0.0% | 3.7% | 0.0% |
| term | 0.0% | 0.0% | 5.0% | 0.0% | 0.0% | 0.0% |

| class/kind | pairs | wrong |
|---|---|---|
| different/label | 11 | 1 (9.1%) |
| different/moved | 55 | 0 (0.0%) |
| different/page | 33 | 1 (3.0%) |
| loading/partial | 60 | 0 (0.0%) |
| loading/skeleton | 36 | 0 (0.0%) |
| loading/spinner | 20 | 0 (0.0%) |
| minor/shift | 50 | 0 (0.0%) |
| minor/text | 44 | 1 (2.3%) |
| same/hover-off | 11 | 3 (27.3%) |
| same/hover-on | 11 | 3 (27.3%) |
| same/redraw | 10 | 0 (0.0%) |
| same/reload | 12 | 0 (0.0%) |
| same/time | 22 | 0 (0.0%) |

Misjudged pairs (group, app, id, target, note, distance):

- different web different-036 target 5 (label-changed) d=0.0000
- different web different-042 target 5 (page-other-strings) d=0.0000
- minor-text term minor-018 target 2 (digits-4) d=0.0783

### pixels >8, best of +-2 px shift (tol 0.0408)

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 50.0% | 0.0% | 0.0% | 3.7% | 0.0% |
| term | 0.0% | 0.0% | 5.0% | 0.0% | 0.0% | 0.0% |

| class/kind | pairs | wrong |
|---|---|---|
| different/label | 11 | 1 (9.1%) |
| different/moved | 55 | 0 (0.0%) |
| different/page | 33 | 1 (3.0%) |
| loading/partial | 60 | 0 (0.0%) |
| loading/skeleton | 36 | 0 (0.0%) |
| loading/spinner | 20 | 0 (0.0%) |
| minor/shift | 50 | 0 (0.0%) |
| minor/text | 44 | 1 (2.3%) |
| same/hover-off | 11 | 3 (27.3%) |
| same/hover-on | 11 | 3 (27.3%) |
| same/redraw | 10 | 0 (0.0%) |
| same/reload | 12 | 0 (0.0%) |
| same/time | 22 | 0 (0.0%) |

Misjudged pairs (group, app, id, target, note, distance):

- different web different-036 target 5 (label-changed) d=0.0000
- different web different-042 target 5 (page-other-strings) d=0.0000
- minor-text term minor-018 target 2 (digits-4) d=0.0708

### exact bytes (tol 0.0000)

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 12.5% | 58.3% | 100.0% | 100.0% | 0.0% | 0.0% |
| term | 13.3% | 0.0% | 75.0% | 90.0% | 0.0% | 0.0% |

| class/kind | pairs | wrong |
|---|---|---|
| different/label | 11 | 0 (0.0%) |
| different/moved | 55 | 0 (0.0%) |
| different/page | 33 | 0 (0.0%) |
| loading/partial | 60 | 0 (0.0%) |
| loading/skeleton | 36 | 0 (0.0%) |
| loading/spinner | 20 | 0 (0.0%) |
| minor/shift | 50 | 48 (96.0%) |
| minor/text | 44 | 39 (88.6%) |
| same/hover-off | 11 | 5 (45.5%) |
| same/hover-on | 11 | 4 (36.4%) |
| same/redraw | 10 | 1 (10.0%) |
| same/reload | 12 | 1 (8.3%) |
| same/time | 22 | 3 (13.6%) |

Misjudged pairs (group, app, id, target, note, distance):

- same web same-001 target 0 (time) d=1.0000
- same web same-005 target 0 (time) d=1.0000
- same web same-006 target 0 (reload) d=1.0000
- minor-text web minor-001 target 0 (badge-1glyph) d=1.0000
- minor-text web minor-002 target 1 (badge-1glyph) d=1.0000
- minor-text web minor-003 target 2 (badge-1glyph) d=1.0000
- minor-text web minor-004 target 3 (badge-1glyph) d=1.0000
- minor-text web minor-005 target 4 (badge-1glyph) d=1.0000
- minor-text web minor-006 target 5 (badge-1glyph) d=1.0000
- minor-text web minor-007 target 0 (badge-2glyph) d=1.0000
- minor-text web minor-008 target 1 (badge-2glyph) d=1.0000
- minor-text web minor-009 target 2 (badge-2glyph) d=1.0000
- minor-text web minor-010 target 3 (badge-2glyph) d=1.0000
- minor-text web minor-011 target 4 (badge-2glyph) d=1.0000
- minor-text web minor-012 target 5 (badge-2glyph) d=1.0000
- minor-text web minor-013 target 0 (badge-3glyph) d=1.0000
- minor-text web minor-014 target 1 (badge-3glyph) d=1.0000
- minor-text web minor-015 target 2 (badge-3glyph) d=1.0000
- minor-text web minor-016 target 3 (badge-3glyph) d=1.0000
- minor-text web minor-017 target 4 (badge-3glyph) d=1.0000
- minor-text web minor-018 target 5 (badge-3glyph) d=1.0000
- minor-text web minor-019 target 0 (badge-4glyph) d=1.0000
- minor-text web minor-020 target 1 (badge-4glyph) d=1.0000
- minor-text web minor-021 target 2 (badge-4glyph) d=1.0000
- minor-text web minor-022 target 3 (badge-4glyph) d=1.0000
- minor-text web minor-023 target 4 (badge-4glyph) d=1.0000
- minor-text web minor-024 target 5 (badge-4glyph) d=1.0000
- minor-shift web minor-025 target 0 (shift-0,+1) d=1.0000
- minor-shift web minor-026 target 1 (shift-0,+1) d=1.0000
- minor-shift web minor-027 target 2 (shift-0,+1) d=1.0000
- minor-shift web minor-028 target 3 (shift-0,+1) d=1.0000
- minor-shift web minor-029 target 4 (shift-0,+1) d=1.0000
- minor-shift web minor-030 target 5 (shift-0,+1) d=1.0000
- minor-shift web minor-031 target 0 (shift-0,-1) d=1.0000
- minor-shift web minor-032 target 1 (shift-0,-1) d=1.0000
- minor-shift web minor-033 target 2 (shift-0,-1) d=1.0000
- minor-shift web minor-034 target 3 (shift-0,-1) d=1.0000
- minor-shift web minor-035 target 4 (shift-0,-1) d=1.0000
- minor-shift web minor-036 target 5 (shift-0,-1) d=1.0000
- minor-shift web minor-037 target 0 (shift-+1,0) d=1.0000
- minor-shift web minor-038 target 1 (shift-+1,0) d=1.0000
- minor-shift web minor-039 target 2 (shift-+1,0) d=1.0000
- minor-shift web minor-040 target 3 (shift-+1,0) d=1.0000
- minor-shift web minor-041 target 4 (shift-+1,0) d=1.0000
- minor-shift web minor-042 target 5 (shift-+1,0) d=1.0000
- minor-shift web minor-043 target 0 (shift--1,0) d=1.0000
- minor-shift web minor-044 target 1 (shift--1,0) d=1.0000
- minor-shift web minor-045 target 2 (shift--1,0) d=1.0000
- minor-shift web minor-046 target 3 (shift--1,0) d=1.0000
- minor-shift web minor-047 target 4 (shift--1,0) d=1.0000
- minor-shift web minor-048 target 5 (shift--1,0) d=1.0000
- minor-shift web minor-049 target 0 (shift-+1,+1) d=1.0000
- minor-shift web minor-050 target 1 (shift-+1,+1) d=1.0000
- minor-shift web minor-051 target 2 (shift-+1,+1) d=1.0000
- minor-shift web minor-052 target 3 (shift-+1,+1) d=1.0000
- minor-shift web minor-053 target 4 (shift-+1,+1) d=1.0000
- minor-shift web minor-054 target 5 (shift-+1,+1) d=1.0000
- same term same-002 target 0 (time) d=1.0000
- same term same-003 target 0 (hover-off) d=1.0000
- same term same-004 target 0 (hover-on) d=1.0000
- same term same-006 target 0 (redraw) d=1.0000
- minor-text term minor-001 target 0 (digits-1) d=1.0000
- minor-text term minor-003 target 2 (digits-1) d=1.0000
- minor-text term minor-004 target 3 (digits-1) d=1.0000
- minor-text term minor-006 target 0 (digits-2) d=1.0000
- minor-text term minor-008 target 2 (digits-2) d=1.0000
- minor-text term minor-009 target 3 (digits-2) d=1.0000
- minor-text term minor-011 target 0 (digits-3) d=1.0000
- minor-text term minor-012 target 1 (digits-3) d=1.0000
- minor-text term minor-013 target 2 (digits-3) d=1.0000
- minor-text term minor-014 target 3 (digits-3) d=1.0000
- minor-text term minor-016 target 0 (digits-4) d=1.0000
- minor-text term minor-017 target 1 (digits-4) d=1.0000
- minor-text term minor-018 target 2 (digits-4) d=1.0000
- minor-text term minor-019 target 3 (digits-4) d=1.0000
- minor-text term minor-020 target 4 (digits-4) d=1.0000
- minor-shift term minor-022 target 1 (offset-+1,0) d=1.0000
- minor-shift term minor-023 target 2 (offset-+1,0) d=1.0000
- minor-shift term minor-024 target 3 (offset-+1,0) d=1.0000
- minor-shift term minor-025 target 4 (offset-+1,0) d=1.0000
- minor-shift term minor-027 target 1 (offset--1,0) d=1.0000
- minor-shift term minor-028 target 2 (offset--1,0) d=1.0000
- minor-shift term minor-029 target 3 (offset--1,0) d=1.0000
- minor-shift term minor-030 target 4 (offset--1,0) d=1.0000
- minor-shift term minor-031 target 0 (offset-0,+1) d=1.0000
- minor-shift term minor-032 target 1 (offset-0,+1) d=1.0000
- minor-shift term minor-033 target 2 (offset-0,+1) d=1.0000
- minor-shift term minor-034 target 3 (offset-0,+1) d=1.0000
- minor-shift term minor-035 target 4 (offset-0,+1) d=1.0000
- minor-shift term minor-036 target 0 (offset-0,-1) d=1.0000
- minor-shift term minor-037 target 1 (offset-0,-1) d=1.0000
- minor-shift term minor-038 target 2 (offset-0,-1) d=1.0000
- minor-shift term minor-039 target 3 (offset-0,-1) d=1.0000
- minor-shift term minor-040 target 4 (offset-0,-1) d=1.0000

## Tolerance sweep: pixels >0, best of +-2 px shift

| tol (fraction of pixels) | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| 0.005 | 7.4% | 50.0% | 70.5% | 0.0% | 0.0% | 0.0% |
| 0.01 | 7.4% | 50.0% | 61.4% | 0.0% | 0.0% | 0.0% |
| 0.02 | 7.4% | 50.0% | 43.2% | 0.0% | 0.0% | 0.0% |
| 0.03 | 0.0% | 50.0% | 22.7% | 0.0% | 0.0% | 0.0% |
| 0.035 | 0.0% | 50.0% | 20.5% | 0.0% | 0.0% | 0.0% |
| 0.04 | 0.0% | 50.0% | 20.5% | 0.0% | 0.0% | 0.0% |
| 0.05 | 0.0% | 50.0% | 2.3% | 0.0% | 0.0% | 0.0% |
| 0.06 | 0.0% | 50.0% | 2.3% | 0.0% | 2.0% | 0.0% |
| 0.08 | 0.0% | 50.0% | 2.3% | 0.0% | 8.1% | 0.0% |
| 0.1 | 0.0% | 50.0% | 0.0% | 0.0% | 20.2% | 0.0% |

Per app at tol 0.035 (pairs: 210 web, 165 term):

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 50.0% | 25.0% | 0.0% | 0.0% | 0.0% |
| term | 0.0% | 0.0% | 15.0% | 0.0% | 0.0% | 0.0% |

Wrong pairs at tol 0.035 by kind:

- different/label: 0 of 11
- different/moved: 0 of 55
- different/page: 0 of 33
- loading/partial: 0 of 60
- loading/skeleton: 0 of 36
- loading/spinner: 0 of 20
- minor/shift: 0 of 50
- minor/text: 9 of 44
- same/hover-off: 3 of 11
- same/hover-on: 3 of 11
- same/redraw: 0 of 10
- same/reload: 0 of 12
- same/time: 0 of 22

smallest 4 different distances without the two visually identical web pairs (different-036, different-042): [0.051666666666666666, 0.051666666666666666, 0.06916666666666667, 0.07083333333333333]

smallest 8 different distances: 0.0517, 0.0517, 0.0678, 0.0678, 0.0692, 0.0708, 0.0708, 0.0736

smallest 8 loading distances: 0.1103, 0.1103, 0.1103, 0.1103, 0.1103, 0.1103, 0.1103, 0.1103

largest 8 same distances: 0.0250, 0.0250, 0.0250, 0.0250, 0.0047, 0.0047, 0.0047, 0.0000

largest 8 minor-text distances: 0.0978, 0.0489, 0.0458, 0.0419, 0.0419, 0.0419, 0.0419, 0.0419

## Tolerance sweep: pixels >8, best of +-2 px shift

| tol (fraction of pixels) | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| 0.005 | 7.4% | 50.0% | 65.9% | 0.0% | 2.0% | 0.0% |
| 0.01 | 7.4% | 50.0% | 61.4% | 0.0% | 2.0% | 0.0% |
| 0.02 | 7.4% | 50.0% | 38.6% | 0.0% | 2.0% | 0.0% |
| 0.03 | 0.0% | 50.0% | 20.5% | 0.0% | 2.0% | 0.0% |
| 0.035 | 0.0% | 50.0% | 20.5% | 0.0% | 2.0% | 0.0% |
| 0.04 | 0.0% | 50.0% | 4.5% | 0.0% | 2.0% | 0.0% |
| 0.05 | 0.0% | 50.0% | 2.3% | 0.0% | 4.0% | 0.0% |
| 0.06 | 0.0% | 50.0% | 2.3% | 0.0% | 7.1% | 0.0% |
| 0.08 | 0.0% | 50.0% | 0.0% | 0.0% | 19.2% | 0.0% |
| 0.1 | 0.0% | 50.0% | 0.0% | 0.0% | 22.2% | 10.3% |

Per app at tol 0.035 (pairs: 210 web, 165 term):

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 50.0% | 25.0% | 0.0% | 3.7% | 0.0% |
| term | 0.0% | 0.0% | 15.0% | 0.0% | 0.0% | 0.0% |

Wrong pairs at tol 0.035 by kind:

- different/label: 1 of 11
- different/moved: 0 of 55
- different/page: 1 of 33
- loading/partial: 0 of 60
- loading/skeleton: 0 of 36
- loading/spinner: 0 of 20
- minor/shift: 0 of 50
- minor/text: 9 of 44
- same/hover-off: 3 of 11
- same/hover-on: 3 of 11
- same/redraw: 0 of 10
- same/reload: 0 of 12
- same/time: 0 of 22

smallest 4 different distances without the two visually identical web pairs (different-036, different-042): [0.04527777777777778, 0.04527777777777778, 0.05277777777777778, 0.05277777777777778]

smallest 8 different distances: 0.0000, 0.0000, 0.0453, 0.0453, 0.0528, 0.0528, 0.0578, 0.0622

smallest 8 loading distances: 0.0947, 0.0947, 0.0947, 0.0947, 0.0947, 0.0947, 0.0947, 0.0947

largest 8 same distances: 0.0244, 0.0244, 0.0244, 0.0244, 0.0047, 0.0047, 0.0047, 0.0000

largest 8 minor-text distances: 0.0708, 0.0408, 0.0386, 0.0381, 0.0381, 0.0381, 0.0381, 0.0381

## Tolerance sweep: pixels >16, best of +-2 px shift

| tol (fraction of pixels) | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| 0.005 | 7.4% | 33.3% | 65.9% | 0.0% | 2.0% | 0.0% |
| 0.01 | 7.4% | 33.3% | 47.7% | 0.0% | 2.0% | 0.0% |
| 0.02 | 7.4% | 33.3% | 34.1% | 0.0% | 2.0% | 0.0% |
| 0.03 | 0.0% | 33.3% | 20.5% | 0.0% | 2.0% | 0.0% |
| 0.035 | 0.0% | 33.3% | 4.5% | 0.0% | 2.0% | 0.0% |
| 0.04 | 0.0% | 33.3% | 2.3% | 0.0% | 2.0% | 0.0% |
| 0.05 | 0.0% | 33.3% | 2.3% | 0.0% | 6.1% | 0.0% |
| 0.06 | 0.0% | 33.3% | 2.3% | 0.0% | 10.1% | 0.0% |
| 0.08 | 0.0% | 33.3% | 0.0% | 0.0% | 20.2% | 0.0% |
| 0.1 | 0.0% | 33.3% | 0.0% | 0.0% | 24.2% | 10.3% |

Per app at tol 0.035 (pairs: 210 web, 165 term):

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 33.3% | 0.0% | 0.0% | 3.7% | 0.0% |
| term | 0.0% | 0.0% | 10.0% | 0.0% | 0.0% | 0.0% |

Wrong pairs at tol 0.035 by kind:

- different/label: 1 of 11
- different/moved: 0 of 55
- different/page: 1 of 33
- loading/partial: 0 of 60
- loading/skeleton: 0 of 36
- loading/spinner: 0 of 20
- minor/shift: 0 of 50
- minor/text: 2 of 44
- same/hover-off: 2 of 11
- same/hover-on: 2 of 11
- same/redraw: 0 of 10
- same/reload: 0 of 12
- same/time: 0 of 22

smallest 4 different distances without the two visually identical web pairs (different-036, different-042): [0.04527777777777778, 0.04527777777777778, 0.05, 0.05]

smallest 8 different distances: 0.0000, 0.0000, 0.0453, 0.0453, 0.0500, 0.0500, 0.0550, 0.0589

smallest 8 loading distances: 0.0931, 0.0931, 0.0931, 0.0931, 0.0931, 0.0931, 0.0931, 0.0931

largest 8 same distances: 0.0244, 0.0244, 0.0244, 0.0244, 0.0047, 0.0047, 0.0047, 0.0000

largest 8 minor-text distances: 0.0622, 0.0392, 0.0336, 0.0328, 0.0328, 0.0328, 0.0328, 0.0328

## Tolerance sweep: pixels differing by >0

| tol (fraction of pixels) | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| 0.005 | 7.4% | 50.0% | 75.0% | 96.0% | 0.0% | 0.0% |
| 0.01 | 7.4% | 50.0% | 61.4% | 96.0% | 0.0% | 0.0% |
| 0.02 | 7.4% | 50.0% | 43.2% | 96.0% | 0.0% | 0.0% |
| 0.03 | 0.0% | 50.0% | 20.5% | 96.0% | 0.0% | 0.0% |
| 0.035 | 0.0% | 50.0% | 20.5% | 96.0% | 0.0% | 0.0% |
| 0.04 | 0.0% | 50.0% | 20.5% | 96.0% | 0.0% | 0.0% |
| 0.05 | 0.0% | 50.0% | 2.3% | 96.0% | 2.0% | 0.0% |
| 0.06 | 0.0% | 50.0% | 2.3% | 96.0% | 2.0% | 0.0% |
| 0.08 | 0.0% | 50.0% | 2.3% | 92.0% | 11.1% | 0.0% |
| 0.1 | 0.0% | 50.0% | 0.0% | 92.0% | 20.2% | 0.0% |

Per app at tol 0.035 (pairs: 210 web, 165 term):

| app | same | hover | minor-text | minor-shift | different | loading |
|---|---|---|---|---|---|---|
| web | 0.0% | 50.0% | 25.0% | 100.0% | 0.0% | 0.0% |
| term | 0.0% | 0.0% | 15.0% | 90.0% | 0.0% | 0.0% |

Wrong pairs at tol 0.035 by kind:

- different/label: 0 of 11
- different/moved: 0 of 55
- different/page: 0 of 33
- loading/partial: 0 of 60
- loading/skeleton: 0 of 36
- loading/spinner: 0 of 20
- minor/shift: 48 of 50
- minor/text: 9 of 44
- same/hover-off: 3 of 11
- same/hover-on: 3 of 11
- same/redraw: 0 of 10
- same/reload: 0 of 12
- same/time: 0 of 22

smallest 4 different distances without the two visually identical web pairs (different-036, different-042): [0.048828125, 0.048828125, 0.064208984375, 0.068115234375]

smallest 8 different distances: 0.0488, 0.0488, 0.0615, 0.0615, 0.0642, 0.0681, 0.0681, 0.0725

smallest 8 loading distances: 0.1011, 0.1011, 0.1011, 0.1011, 0.1011, 0.1011, 0.1011, 0.1011

largest 8 same distances: 0.0220, 0.0220, 0.0220, 0.0220, 0.0042, 0.0042, 0.0042, 0.0000

largest 8 minor-text distances: 0.0896, 0.0454, 0.0425, 0.0410, 0.0410, 0.0410, 0.0410, 0.0410

## Tolerance chosen on one app, tested on the other (three lowest-cost methods)

| method | tol from web | rates on term at that tol: same / hover / minor-text / minor-shift / different / loading | tol from term | rates on web at that tol: same / hover / minor-text / minor-shift / different / loading |
|---|---|---|---|---|
| pixels >0, best of +-2 px shift | 0.0419 | 0.0% / 0.0% / 15.0% / 0.0% / 0.0% / 0.0% | 0.0489 | 0.0% / 50.0% / 0.0% / 0.0% / 0.0% / 0.0% |
| pixels >4, best of +-2 px shift | 0.0403 | 0.0% / 0.0% / 15.0% / 0.0% / 0.0% / 0.0% | 0.0436 | 0.0% / 50.0% / 0.0% / 0.0% / 3.7% / 0.0% |
| pixels >8, best of +-2 px shift | 0.0381 | 0.0% / 0.0% / 15.0% / 0.0% / 0.0% / 0.0% | 0.0408 | 0.0% / 50.0% / 0.0% / 0.0% / 3.7% / 0.0% |
