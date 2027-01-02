.POSIX:
.SUFFIXES: .o .c

PREFIX = /usr/local
BINDIR = $(PREFIX)/bin

COMMOBJ  = main.o lib.o obj.o elf.o words.o util.o parse.o abi.o cfg.o slots.o mem.o ssa.o alias.o load.o \
           copy.o fold.o gvn.o gcm.o simpl.o div.o ifopt.o loop.o hd.o live.o split.o spill.o color.o rega.o \
           postopt.o emit.o
AMD64OBJ = amd64/targ.o amd64/ret.o amd64/sysv.o amd64/isel.o amd64/vec.o amd64/zeros.o amd64/emit.o amd64/enc.o amd64/winabi.o
ARM64OBJ = arm64/targ.o arm64/abi.o arm64/isel.o arm64/emit.o arm64/enc.o
RV64OBJ  = rv64/targ.o rv64/abi.o rv64/isel.o rv64/emit.o
OBJ      = $(COMMOBJ) $(AMD64OBJ) $(ARM64OBJ) $(RV64OBJ)

SRCALL   = $(OBJ:.o=.c)

CC       = cc
HD       = hd
CFLAGS   = -std=c11 -g -Wall -Wextra -Wpedantic

qbe: $(OBJ)
	$(CC) $(LDFLAGS) $(OBJ) -o $@

.c.o:
	$(CC) $(CFLAGS) -c $< -o $@

$(OBJ): all.h ops.h qbe.h
$(AMD64OBJ): amd64/all.h amd64/vec.h
$(ARM64OBJ): arm64/all.h
$(RV64OBJ): rv64/all.h
main.o lib.o: config.h

config.h:
	@case `uname` in                               \
	*Darwin*)                                      \
		case `uname -m` in                     \
		*arm64*)                               \
			echo "#define Deftgt T_arm64_apple";\
			;;                             \
		*)                                     \
			echo "#define Deftgt T_amd64_apple";\
			;;                             \
		esac                                   \
		;;                                     \
	*)                                             \
		case `uname -m` in                     \
		*aarch64*|*arm64*)                     \
			echo "#define Deftgt T_arm64"; \
			;;                             \
		*riscv64*)                             \
			echo "#define Deftgt T_rv64";  \
			;;                             \
		*)                                     \
			echo "#define Deftgt T_amd64_sysv";\
			;;                             \
		esac                                   \
		;;                                     \
	esac > $@

install: qbe
	mkdir -p "$(DESTDIR)$(BINDIR)"
	install -m755 qbe "$(DESTDIR)$(BINDIR)/qbe"

uninstall:
	rm -f "$(DESTDIR)$(BINDIR)/qbe"

# qbe that writes arm64 objects to files, for the tests of them
qbe-arm64: $(OBJ) tools/elf-arm64.o
	$(CC) $(LDFLAGS) $(OBJ:elf.o=tools/elf-arm64.o) -o $@

tools/elf-arm64.o: elf.c all.h ops.h qbe.h

threads: $(OBJ) tools/threads.c
	$(CC) $(CFLAGS) $(LDFLAGS) -o tools/threads tools/threads.c $(filter-out main.o,$(OBJ)) -lpthread

# every instruction with every kind of operand, as a release of hd encodes it
forms: tools/forms
	tools/forms.py

tools/forms: tools/forms.c $(SRCALL) all.h ops.h qbe.h amd64/all.h amd64/vec.h arm64/all.h
	$(CC) $(CFLAGS) -w -O1 -DNDEBUG $(LDFLAGS) -o $@ tools/forms.c $(filter-out main.c lib.c,$(SRCALL))

clean:
	rm -f *.o */*.o qbe qbe-arm64

clean-gen: clean
	rm -f config.h

check: qbe forms
	tools/test.sh all

# each way that hd uses QBE: as text, as objects, and from words, without
# weights of blocks and with random ones.  `make -j check-modes` runs them at once, and
# TARGET=arm64 in qemu.
check-modes: check-text check-text-1 check-obj check-words check-obj-1 check-obj-2 check-obj-3

check-text: qbe
	tools/test.sh all

check-text-1: qbe
	SEED=1 tools/test.sh all

check-obj: qbe qbe-arm64
	OBJ=1 tools/test.sh all

check-words: qbe qbe-arm64
	WORDS=1 OBJ=1 tools/test.sh all

check-obj-1 check-obj-2 check-obj-3: qbe qbe-arm64
	OBJ=1 SEED=$(@:check-obj-%=%) tools/test.sh all

# every operation on vectors against C, in objects, with an hd
check-vectors: qbe qbe-arm64
	case `./qbe '-t?'` in arm64) q=./qbe-arm64;; *) q=./qbe;; esac; \
	$(HD) --release tools/vectest.hd -- --object --qbe $$q

# random functions, the same ones each time, against the same ones in C
check-random: qbe qbe-arm64
	case `./qbe '-t?'` in arm64) q=./qbe-arm64;; *) q=./qbe;; esac; \
	$(HD) --release tools/progtest.hd -- --count 800 --qbe $$q

# an x86-64 object holds what the assembler makes of the text
check-same: qbe
	tools/objcmp.py ./qbe `grep -LE '^# skip.* obj( |$$)' test/[!_]*.ssa`

check-x86_64: qbe
	TARGET=x86_64 tools/test.sh all

check-arm64: qbe
	TARGET=arm64 tools/test.sh all

check-rv64: qbe
	TARGET=rv64 tools/test.sh all

check-amd64_win: qbe
	TARGET=amd64_win tools/test.sh all

src:
	@echo $(SRCALL)

80:
	@for F in $(SRCALL);                       \
	do                                         \
		awk "{                             \
			gsub(/\\t/, \"        \"); \
			if (length(\$$0) > $@)     \
				printf(\"$$F:%d: %s\\n\", NR, \$$0); \
		}" < $$F;                          \
	done

wc:
	@wc -l $(SRCALL)

.PHONY: clean clean-gen forms check check-modes check-text check-text-1 check-obj \
	check-words check-obj-1 check-obj-2 check-obj-3 check-vectors check-random \
	check-same check-arm64 check-rv64 check-amd64_win src 80 wc install uninstall
