#!/bin/sh

dir=`dirname "$0"`
if [ -z "${bin:-}" ]; then
	bin=$dir/../qbe
fi
if [ -z "${binref:-}" ]; then
	binref=${bin}.ref
fi

tmp=/tmp/qbe.$$

# OBJ=1 tests the object output, and SEED=n random weights of blocks.  With
# WORDS=1, qbe reads each test as words (qbe.h), which is what hd writes.  The
# first line of a test names the targets that it is not for (`skip arm64`), and
# with `-text` or `-obj` the output (`skip arm64-text`, `skip obj`, `skip words`).
#
# A section `code TARGET` of a test (amd64 or arm64) says what its object holds
# of each optimization that the test is about, one line each:
#
#	FUNCTION COUNT REGEX
#
# So many instructions of the function, as objdump prints them, match, or at
# least one if COUNT is `+`.  A regex with a `;` is for the whole function, its
# instructions one after the other with `; ` between them.  In a section
# `code TARGET SEED` the blocks have the random weights of that seed.
drv=$tmp.c
asm=$tmp.s
want=$tmp.want
words=$tmp.w
def=
form=text
asmref=$tmp.ref.s
exe=$tmp.exe
out=$tmp.out
if [ -n "${OBJ:-}" ]; then
	asm=$tmp.o
	form=obj
	# a driver can look at the code, but not where weights are random
	def=${SEED:--DOBJ}
	def=${def##[0-9]*}
fi
if [ -n "${SEED:-}" ]; then
	bin="$bin -r $SEED"
fi

qemu_not_needed() {
	"$@"
}

cc=
find_cc_and_qemu() {
	if [ -n "$cc" ]; then
		return
	fi
	target="$1"
	candidate_cc="$2"
	if $candidate_cc -v >/dev/null 2>&1; then
		cc=$candidate_cc
		echo "cc: $cc"

		if [ "$target" = "$(uname -m)" ]
		then
			qemu=qemu_not_needed
			echo "qemu: not needed, testing native architecture"
		else
			qemu="$3"
			if $qemu -version >/dev/null 2>&1
			then
				sysroot=$($candidate_cc -print-sysroot)
				if [ -n "$sysroot" ]; then
					qemu="$qemu -L $sysroot"
				fi
				echo "qemu: $qemu"
			elif $qemu --version >/dev/null 2>&1
			then
				# wine
				:
			else
				qemu=
				echo "qemu: not found"
			fi
		fi
		echo

	fi
}

init() {
	case "$TARGET" in
	arm64)
		for p in aarch64-linux-musl aarch64-linux-gnu
		do
			find_cc_and_qemu aarch64 "$p-gcc -no-pie -static" "qemu-aarch64"
		done
		if test -z "$cc" -o -z "$qemu"
		then
			echo "Cannot find arm64 compiler or qemu."
			exit 77
		fi
		bin="$bin -t arm64"
		;;
	rv64)
		for p in riscv64-linux-musl riscv64-linux-gnu
		do
			find_cc_and_qemu riscv64 "$p-gcc -no-pie -static" "qemu-riscv64"
		done
		if test -z "$cc" -o -z "$qemu"
		then
			echo "Cannot find riscv64 compiler or qemu."
			exit 77
		fi
		bin="$bin -t rv64"
		;;
	x86_64)
		for p in x86_64-linux-musl x86_64-linux-gnu
		do
			find_cc_and_qemu x86_64 "$p-gcc -no-pie -static" "qemu-x86_64"
		done
		if test -z "$cc" -o -z "$qemu"
		then
			echo "Cannot find x86_64 compiler or qemu."
			exit 77
		fi
		bin="$bin -t amd64_sysv"
		;;
	amd64_win)
		for p in x86_64-w64-mingw32
		do
			find_cc_and_qemu x86_64-w64 "$p-gcc -static" "wine"
		done
		if test -z "$cc"
		then
			echo "Cannot find windows compiler or wine."
			exit 1
		fi
		export WINEDEBUG=-all
		bin="$bin -t amd64_win"
		;;
	"")
		case `uname` in
		*Darwin*)
			cc="cc"
			;;
		*OpenBSD*)
			cc="cc -nopie -lpthread"
			;;
		*FreeBSD*)
			cc="cc -lpthread"
			;;
		*)
			cc="${CC:-cc}"
			ccpost="-lpthread"
			;;
		esac
		TARGET=`$bin -t?`
		;;
	*)
		echo "Unknown target '$TARGET'."
		exit 77
		;;
	esac
}

cleanup() {
	rm -f $drv $asm $exe $out $want $words
}

extract() {
	WHAT="$1"
	FILE="$2"

	awk "
		/^# >>> $WHAT/ {
			p = 1
			next
		}
		/^# <<</ {
			p = 0
		}
		p
	" $FILE \
	| sed -e 's/# //' \
	| sed -e 's/#$//'
}

code() {
	case "$TARGET" in
	x86_64|amd64_sysv)
		section="code amd64"
		;;
	arm64)
		section="code arm64"
		;;
	*)
		return 0
		;;
	esac
	extract "$section\$" $1 > $want
	if test -s $want && ! counts
	then
		return 1
	fi
	for seed in `sed -n "s/^# >>> $section \([0-9]\)/\1/p" $1`
	do
		extract "$section $seed\$" $1 > $want
		if ! $bin -r $seed -o $asm $1 || ! counts
		then
			echo "with the weights of seed $seed"
			return 1
		fi
	done
}

counts() {
	case "$cc" in
	*-gcc*)
		objdump=${cc%%-gcc*}-objdump
		;;
	*)
		objdump=objdump
		;;
	esac
	$objdump -drw --no-show-raw-insn $asm | awk '
		NR == FNR {
			if (NF < 3)
				next
			fn[++n] = $1
			count[n] = $2
			$1 = $2 = ""
			sub(/^ +/, "")
			regex[n] = $0
			next
		}
		/^[0-9a-f]+ <.*>:$/ {
			name = substr($2, 2, length($2) - 3)
			seen[name] = 1
			next
		}
		/^[ \t]+[0-9a-f]+:/ {
			sub(/^[ \t]+[0-9a-f]+:[ \t]*/, "")
			gsub(/[ \t]+/, " ")
			text[name] = text[name] "\t" $0 "\n"
			whole[name] = whole[name] $0 "; "
			for (i=1; i<=n; i++)
				if (fn[i] == name && $0 ~ regex[i])
					got[i]++
		}
		END {
			for (i=1; i<=n; i++)
				if (regex[i] ~ /;/)
					got[i] = gsub(regex[i], "&", whole[fn[i]])
			for (i=1; i<=n; i++) {
				if (seen[fn[i]] && (count[i] == "+" ? got[i] > 0 : got[i]+0 == count[i]))
					continue
				bad = 1
				printf "%s: %d of /%s/, not %s\n", fn[i], got[i], regex[i], count[i]
				show[fn[i]] = 1
			}
			for (name in show)
				printf "%s:\n%s", name, text[name]
			exit bad
		}
	' $want -
}

once() {
	t="$1"

	if ! test -f $t
	then
		echo "invalid test file $t" >&2
		exit 1
	fi

	if
		sed -e 1q $t |
		grep -E "skip.* ($TARGET(-$form)?|$form${WORDS:+|words})( |$)" \
		>/dev/null
	then
		printf "%-45s[skip]\n" "$(basename $t)..."
		return 0
	fi

	printf "%-45s" "$(basename $t)..."

	il=$t
	if [ -n "${WORDS:-}" ]; then
		il=$words
		$dir/../qbe -w -o $il $t
	fi

	if ! $bin -o $asm $il
	then
		echo "[qbe fail]"
		return 1
	fi

	if test -x "$binref"
	then
		$binref -o $asmref $t 2>/dev/null
	fi

	extract driver $t > $drv
	extract output $t > $out

	if test -s $drv
	then
		src="$drv $asm"
	else
		src="$asm"
	fi

	if ! $cc $def -g -o $exe $src $ccpost
	then
		echo "[cc fail]"
		return 1
	fi

	if test -s $out
	then
		$qemu $exe a b c | tr -d '\r' | diff -u - $out
		ret=$?
		reason="output"
	else
		# a test that has no output section prints nothing
		$qemu $exe a b c > $out
		ret=$?
		reason="returned $ret"
		if test -s $out
		then
			cat $out
			if test $ret -eq 0
			then
				ret=1
				reason="unexpected output"
			fi
		fi
	fi

	if test $ret -ne 0
	then
		echo "[$reason fail]"
		return 1
	fi

	if test -n "$def" && ! code $t
	then
		echo "[code fail]"
		return 1
	fi

	echo "[ok]"

	if test -f $asmref && ! cmp -s $asm $asmref
	then
		loc0=`wc -l $asm    | cut -d' ' -f1`
		loc1=`wc -l $asmref | cut -d' ' -f1`
		printf "    asm diff: %+d\n" $(($loc0 - $loc1))
		return 0
	fi
}

trap cleanup EXIT

init

if [ $form = obj ]; then
	if [ "$TARGET" = arm64 ]; then
		# `make qbe-arm64`: qbe itself writes objects for x86-64 only
		bin="$dir/../qbe-arm64${bin#$dir/../qbe}"
	fi
	bin="$bin -c"
fi

if test -z "$1"
then
	echo "usage: tools/test.sh {all, SSAFILE}" 2>&1
	exit 1
fi

case "$1" in
"all")
	fail=0
	count=0
	for t in $dir/../test/[!_]*.ssa
	do
		once $t
		fail=`expr $fail + $?`
		count=`expr $count + 1`
	done
	if test $fail -ge 1
	then
		echo
		echo "$fail of $count tests failed!"
	else
		echo
		echo "All is fine!"
	fi
	exit $fail
	;;
*)
	once $1
	exit $?
	;;
esac
