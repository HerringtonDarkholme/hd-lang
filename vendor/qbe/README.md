QBE 1.3 (https://c9x.me/compile/, MIT, `LICENSE`), the source of `qbe_1.3.orig.tar.xz` with SHA-256 `d587905d620dc5e1d2bfa7c2cc642b9b837aa89a3188c6e37b53d756cf66e320`, with hd's changes on top. The first commit of this directory holds the stock source, so `git diff <that commit> -- vendor/qbe` shows every change.

`README` is QBE's own.

`live.c`, `spill.c` and `rega.c`, with the inline helpers they use in `all.h`, are based on [pion](https://github.com/AFK-surf/pion)'s copy of QBE at commit `28df0fe23b35c14d4f7a541f2878ccdb49394163` (MIT, `LICENSE-pion`), without its jump tables.

`color.c` chooses registers for a whole function before `rega.c` assigns them, after [regalloc2](https://github.com/bytecodealliance/regalloc2)'s bundles, and `split.c` keeps a loop variable and its next value in one register, after LLVM's loop strength reduction. Both are hd's own code.
