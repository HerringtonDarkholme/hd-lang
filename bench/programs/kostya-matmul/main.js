// I/O adapter of matmul/matmul.js from kostya/benchmarks
// pinned at 83852b246c4f6342ba676d3f2eabc21c3089ef18 (MIT).
// Matrix generation, transpose and ijk accumulation are unchanged.
// See SOURCE.md for upstream URLs and adapter changes.

'use strict';


const matrix = {
    new: function (n) {
        const a = new Array(n);
        for (let i = 0; i < n; i++) a[i] = new Float64Array(n);
        return a;
    },
    T: function (a, n) {
        const y = matrix.new(n);
        for (let i = 0; i < n; i++) {
            for (let j = 0; j < n; j++) {
                y[i][j] = a[j][i];
            }
        }
        return y;
    },
    mul: function (a, b, n) {
        const y = matrix.new(n);
        const c = matrix.T(b, n);
        for (let i = 0; i < n; i++) {
            for (let j = 0; j < n; j++) {
                let sum = 0;
                for (let k = 0; k < n; k++) sum = sum + a[i][k] * c[j][k];
                y[i][j] = sum;
            }
        }
        return y;
    }
};

function matgen(n, seed) {
    const y = matrix.new(n);
    const tmp = seed / n / n;
    for (let i = 0; i < n; i++) {
        for (let j = 0; j < n; j++) {
            y[i][j] = tmp * (i - j) * (i + j);
        }
    }
    return y;
}

function calc(n) {
    n = n >> 1 << 1;
    const a = matgen(n, 1.0);
    const b = matgen(n, 2.0);
    const c = matrix.mul(a, b, n);
    return c[n / 2][n / 2];
}

(async function() {
    const n = process.argv.length > 2 ? parseInt(process.argv[2]) : 100;

    const left = calc(101);
    const right = -18.67;
    if (Math.abs(left - right) > 0.1) {
        console.error(`${left} != ${right}`)
        process.exit(1);
    }

    const results = calc(n);

    console.log(results.toFixed(6));
})();
