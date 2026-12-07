import assert from "node:assert/strict";
import { test } from "node:test";
import { createPackageRuntime, readPackageContract } from "./package-providers.ts";
import { Dec, Enc, HostContract } from "./wire.ts";
import { createCoreHost, pendingOperation, isAsciiUrl, writtenHost } from "./core.ts";
import { identityName } from "./core-package.ts";

type Dynamic = ReturnType<typeof JSON.parse>;
const jspi = WebAssembly as typeof WebAssembly & {
  promising(call: Dynamic): () => Promise<number>;
};

const runtime = (): Dynamic => createPackageRuntime({});
const encode = (codec: Dynamic, value: Dynamic): Uint8Array => {
  const error = new Enc();
  codec.enc(error, value, []);
  return error.done();
};
const roundTrip = (codec: Dynamic, value: Dynamic): Dynamic => {
  const data = new Dec(encode(codec, value));
  const result = codec.dec(data);
  assert.equal(data.at, data.input.length);
  return result;
};

test("package codecs retain exact integer ranges, float widths and void", () => {
  const codecs = runtime();
  for (const bits of [8, 16, 32, 64]) {
    for (const signed of [false, true]) {
      const integerCodec = codecs.int(bits, signed);
      const low = signed ? -(1n << BigInt(bits - 1)) : 0n;
      const high = (1n << BigInt(bits - (signed ? 1 : 0))) - 1n;
      for (const count of [low, 0n, high]) {
        assert.equal(roundTrip(integerCodec, count), bits === 64 ? count : Number(count));
      }
      for (const bad of [low - 1n, high + 1n, 1.1, NaN, Infinity, "1", null]) {
        assert.throws(() => encode(integerCodec, bad), HostContract);
      }
    }
  }
  assert.equal(encode(codecs.f32, 1.25).length, 4);
  assert.equal(encode(codecs.f64, 1.25).length, 8);
  assert.equal(roundTrip(codecs.f32, 1 / 3), Math.fround(1 / 3));
  assert.ok(Object.is(roundTrip(codecs.f64, -0), -0));
  assert.ok(Number.isNaN(roundTrip(codecs.f32, NaN)));
  assert.equal(roundTrip(codecs.unit, undefined), undefined);
  assert.throws(() => encode(codecs.unit, null), HostContract);
  assert.throws(() => codecs.f64.dec(new Dec(new Uint8Array(7))), HostContract);
  assert.throws(() => encode(codecs.bool, 1), HostContract);
  assert.equal(roundTrip(codecs.bool, false), false);
});

test("package codecs own their data and preserve names including __proto__", () => {
  const codecs = runtime();
  const record = codecs.record([
    ["__proto__", codecs.str],
    ["number", codecs.int(64, false)],
  ]);
  const input = Object.fromEntries([
    ["__proto__", "literal data"],
    ["number", 18446744073709551615n],
  ]);
  const result = roundTrip(record, input);
  assert.deepEqual(result, input);
  assert.equal(Object.getPrototypeOf(result), Object.prototype);
  assert.throws(() => encode(record, { number: 1n }), HostContract);
  assert.deepEqual(roundTrip(codecs.bytes, new Uint8Array([0, 255])), new Uint8Array([0, 255]));
  assert.throws(() => encode(codecs.bytes, [1]), HostContract);
  assert.deepEqual(
    roundTrip(codecs.tuple([codecs.char, codecs.option(codecs.str)]), ["🦉", null]),
    ["🦉", null],
  );
  assert.throws(() => encode(codecs.char, "two"), HostContract);
  assert.throws(() => encode(codecs.char, "\ud800"), HostContract);
  assert.deepEqual(roundTrip(codecs.list(codecs.unit), [undefined, undefined]), [
    undefined,
    undefined,
  ]);
  const enumeration = codecs.enumeration([
    ["Empty", []],
    ["Broken", [["reason", codecs.str]]],
  ]);
  assert.deepEqual(roundTrip(enumeration, { tag: "Broken", fields: { reason: "why" } }), {
    tag: "Broken",
    fields: { reason: "why" },
  });
  assert.throws(() => encode(enumeration, { tag: "Other" }), HostContract);
  const res = codecs.result(codecs.str, enumeration);
  assert.deepEqual(roundTrip(res, { ok: false, error: { tag: "Empty", fields: {} } }), {
    ok: false,
    error: { tag: "Empty", fields: {} },
  });
  const withTag = codecs.enumeration([["Event", [["tag", codecs.int(32, false)]]]]);
  assert.deepEqual(roundTrip(withTag, { tag: "Event", fields: { tag: 7 } }), {
    tag: "Event",
    fields: { tag: 7 },
  });
  assert.throws(() => encode(res, { ok: 0, error: {} }), HostContract);
  const privateValue = {
    large: 18446744073709551615n,
    signed: -9223372036854775808n,
    float: 1.0,
    nested: [null, false, "🦉", { empty: [] }],
    __proto__: null,
  };
  assert.deepEqual(roundTrip(codecs.json, privateValue), { ...privateValue });
  assert.equal(
    roundTrip(codecs.json, "a custom string representation"),
    "a custom string representation",
  );
  assert.ok(Object.is(roundTrip(codecs.json, -0), -0));
});

test("package contract reader rejects truncated, noncanonical and unknown versions", () => {
  const empty = new Uint8Array([2, 0, 0, 0, 0]);
  assert.deepEqual(readPackageContract(empty), []);
  for (let count = 0; count < empty.length; count++) {
    assert.throws(() => readPackageContract(empty.subarray(0, count)), HostContract);
  }
  for (const bytes of [
    [1, 0, 0, 0, 0],
    [2, 0, 0, 0, 128, 0],
    [2, 0, 0, 0, 0, 0],
    [2, 0, 0, 0, 255, 255, 255, 255, 15],
  ]) {
    assert.throws(() => readPackageContract(new Uint8Array(bytes)), HostContract);
  }
});

test("private Serde values retain numeric kind, deep containers and literal object keys", () => {
  const codecs = runtime();
  const input = Object.fromEntries([
    ["__proto__", { count: 9007199254740993n }],
    ["f", 1.0],
  ]);
  assert.deepEqual(roundTrip(codecs.json, input), input);
  const wire = (tokens: Dynamic): Dec => {
    const error = new Enc();
    error.str(JSON.stringify(tokens));
    return new Dec(error.done());
  };
  assert.equal(codecs.json.dec(wire([["f", "3ff0000000000000"]])), 1);
  assert.equal(codecs.json.dec(wire([["u", "1"]])), 1n);
  for (const tokens of [
    [],
    [["u", "18446744073709551616"]],
    [["f", "7ff0000000000000"]],
    [["i", "-9223372036854775809"]],
    [["a", 2], ["n"]],
    [["o", 1], ["b", true], ["n"]],
    [["n"], ["n"]],
  ]) {
    assert.throws(() => codecs.json.dec(wire(tokens)), HostContract);
  }
  for (const bad of [undefined, () => {}, 1n << 64n, -(1n << 63n) - 1n, new Date(), [undefined]]) {
    assert.throws(() => encode(codecs.json, bad), HostContract);
  }
  const cyclic: Dynamic = {};
  cyclic.self = cyclic;
  assert.throws(() => encode(codecs.json, cyclic), /cyclic/);
  const shared = { value: 7n };
  assert.deepEqual(roundTrip(codecs.json, [shared, shared]), [shared, shared]);
  let deep = null;
  for (let i = 0; i < 128; ++i) {
    deep = [deep];
  }
  let decoded = roundTrip(codecs.json, deep);
  for (let i = 0; i < 128; ++i) {
    assert.equal(decoded.length, 1);
    decoded = decoded[0];
  }
  assert.equal(decoded, null);
});

// A tiny module with the real contract custom section and exchange memory.
// Its methods are driven directly so readiness and delivery can be separated.
function operationHost(
  wait: Dynamic,
  {
    suspends = true,
    grants = {},
    extraEnv = {},
    generatedIdentity,
    blocking = false,
  }: Dynamic = {},
): Dynamic {
  const identity = { package: "tests/sdk", version: "1.0.0", trait_path: "Source" };
  const moduleName = "hd:pkg:readiness-test";
  const error = new Enc();
  error.leb(1);
  error.str(identity.package).str(identity.version).str(identity.trait_path).str(moduleName);
  error.leb(1).str("pkg.Source").leb(0).leb(1);
  error
    .str("wait")
    .str("wait")
    .leb(suspends ? 1 : 0)
    .leb(0)
    .leb(6);
  const contract = new Uint8Array([2, 0, 0, 0, ...error.done()]);
  const custom = new Uint8Array([...new Enc().str("hd.capabilities").done(), ...contract]);
  const memory = new Enc().leb(1).leb(0).leb(1).done();
  const exported = new Enc()
    .leb(blocking ? 2 : 1)
    .str("hd.x")
    .leb(2)
    .leb(0);
  if (blocking) {
    exported.str("block").leb(0).leb(1);
  }
  const functions = blocking
    ? new Enc()
        .leb(1)
        .bytes(new Enc().leb(1).leb(0x60).leb(0).leb(1).leb(0x7f).done())
        .leb(2)
        .bytes(new Enc().leb(1).str("hd:rt").str("block").leb(0).leb(0).done())
        .leb(3)
        .bytes(new Enc().leb(1).leb(0).done())
        .done()
    : new Uint8Array();
  const code = blocking
    ? new Enc()
        .leb(10)
        .bytes(
          new Enc()
            .leb(1)
            .bytes(new Uint8Array([0, 16, 0, 11]))
            .done(),
        )
        .done()
    : new Uint8Array();
  const bytes = new Uint8Array([
    0,
    97,
    115,
    109,
    1,
    0,
    0,
    0,
    ...new Enc().leb(0).bytes(custom).done(),
    ...functions,
    ...new Enc().leb(5).bytes(memory).leb(7).bytes(exported.done()).done(),
    ...code,
  ]);
  const module = new WebAssembly.Module(bytes);
  let descriptor;
  const host = createCoreHost(
    { out() {}, err() {} },
    {
      ...extraEnv,
      module,
      createPackageRuntime,
      grants: { "pkg.Source": true, ...grants },
      packageBindings(runtime: Dynamic) {
        descriptor = {
          identity: generatedIdentity,
          module: moduleName,
          handle: false,
          methods: [
            {
              name: "wait",
              member: "wait",
              wait: suspends ? "may" : "never",
              params: [],
              result: runtime.str,
            },
          ],
        };
        return runtime.bind(
          contract,
          [descriptor],
          [{ identity, module: moduleName, contract, implementation: { wait } }],
        );
      },
    },
  );
  const instance = new WebAssembly.Instance(module, host.imports);
  host.prime(instance);
  return {
    host,
    instance,
    contract,
    descriptor,
    module,
    moduleName,
    identity,
    target: host.imports[moduleName],
    finish(id: number) {
      const length = host.imports[moduleName]["wait.finish"](id);
      return new Dec(
        new Uint8Array((instance.exports["hd.x"] as WebAssembly.Memory).buffer, 0, length),
      ).str();
    },
  };
}

test("an identity names its version only when it has one, as the Rust host does", () => {
  const trait_path = "main.Server";
  assert.equal(
    identityName({ package: "example.org/sdk", version: "1.2.3", trait_path }),
    "example.org/sdk@1.2.3/main.Server",
  );
  assert.equal(
    identityName({ package: "local:7269fb96", version: "", trait_path }),
    "local:7269fb96/main.Server",
  );
});

test("provider interface identity stays checked and immutable after metadata changes", () => {
  const expected = { package: "tests/sdk", version: "1.0.0", trait_path: "Source" };
  let calls = 0;
  const operation = operationHost(
    (context: Dynamic) => {
      calls++;
      const identity = context.interfaceIdentity;
      assert.deepEqual(identity, expected);
      assert.equal(Object.isFrozen(identity), true);
      for (const key of Object.keys(expected)) {
        assert.equal(Reflect.set(identity, key, "forged"), false);
      }
      assert.equal(Reflect.set(context, "interfaceIdentity", {}), false);
      assert.equal(Reflect.defineProperty(context, "interfaceIdentity", { value: {} }), false);
      assert.equal(Reflect.deleteProperty(context, "interfaceIdentity"), false);
      return "checked";
    },
    { suspends: false },
  );
  try {
    operation.target.wait();
    operation.descriptor.module = "hd:pkg:forged";
    operation.descriptor.handle = true;
    operation.descriptor.methods[0].member = "forged";
    operation.descriptor.methods[0].params.push({});
    operation.identity.package = "forged";
    operation.contract.fill(0);
    operation.target.wait();
    assert.equal(calls, 2);
  } finally {
    operation.host.close();
  }
});

test("generated identity claims cannot substitute for the checked interface", () => {
  let calls = 0;
  assert.throws(
    () =>
      operationHost(
        () => {
          calls++;
        },
        {
          suspends: false,
          generatedIdentity: {
            package: "forged",
            version: "",
            trait_path: "Forged",
          },
        },
      ),
    /generated method shapes do not match/,
  );
  assert.equal(calls, 0);
});

test("settled package Promises wake JSPI without timer ticks", async (context) => {
  context.mock.method(globalThis, "setTimeout", () => {
    throw new Error("a Promise completion is not a timer");
  });
  context.mock.method(globalThis, "setImmediate", () => {
    throw new Error("a Promise completion must not spin");
  });
  const operation = operationHost(async () => "resolved", { blocking: true });
  const block = jspi.promising(operation.instance.exports.block);
  try {
    for (let i = 0; i < 1_000; i++) {
      const [, id] = operation.target["wait.start"]();
      assert.equal(await block(), 1);
      assert.equal(operation.finish(id), "resolved");
    }
  } finally {
    operation.host.close();
  }
});

for (const rejects of [false, true]) {
  test(`a slow package Promise wakes only on settlement (rejects ${rejects})`, async (context) => {
    context.mock.method(globalThis, "setTimeout", () => {
      throw new Error("a slow Promise has no polling timer");
    });
    context.mock.method(globalThis, "setImmediate", () => {
      throw new Error("a slow Promise must not spin");
    });
    let settle: (value: string) => void = () => {
      throw new Error("provider not started");
    };
    const operation = operationHost(
      () =>
        new Promise<string>((resolve, reject) => {
          settle = rejects ? reject : resolve;
        }),
      { blocking: true },
    );
    try {
      const [, id] = operation.target["wait.start"]();
      const options = operation.host.core.st.ops.get(id);
      const poll = options.poll;
      let probes = 0;
      options.poll = () => {
        probes++;
        return poll();
      };
      const blocked = jspi.promising(operation.instance.exports.block)();
      const result = rejects ? assert.rejects(blocked, /provider .* rejected: failed/) : blocked;
      for (let i = 0; i < 1_000; i++) {
        await Promise.resolve();
      }
      assert.equal(probes, 0, "an unnotified Promise is never probed");
      settle(rejects ? "failed" : "resolved");
      if (rejects) {
        await result;
      } else {
        assert.equal(await result, 1);
        assert.equal(operation.finish(id), "resolved");
      }
      assert.equal(probes, 1, "one probe on notified delivery");
    } finally {
      operation.host.close();
    }
  });
}

test("a Promise wake cancels its competing real timer", async (context) => {
  const schedule = globalThis.setTimeout;
  const cancel = globalThis.clearTimeout;
  let timers = 0,
    cleared = 0;
  context.mock.method(globalThis, "setTimeout", (...args: Parameters<typeof setTimeout>) => {
    timers++;
    assert.ok(Number(args[1]) > 10_000, "only the real Clock deadline is scheduled");
    return schedule(...args);
  });
  context.mock.method(globalThis, "clearTimeout", (...args: Parameters<typeof clearTimeout>) => {
    cleared++;
    return cancel(...args);
  });
  const operation = operationHost(async () => "resolved", { blocking: true });
  try {
    const [, id] = operation.target["wait.start"]();
    operation.host.imports["hd:Clock"]["sleep.start"](60_000_000_000n);
    assert.equal(await jspi.promising(operation.instance.exports.block)(), 1);
    assert.equal(operation.finish(id), "resolved");
    assert.equal(timers, 1);
    assert.equal(cleared, 1, "a settled call leaves no live deadline timer");
  } finally {
    operation.host.close();
  }
});

test("only Promise-backed package waits require a JSPI stack", async () => {
  let readyPromise = true;
  const operation = operationHost(() =>
    readyPromise ? Promise.resolve("resolved") : new Promise(() => {}),
  );
  try {
    const [, id] = operation.target["wait.start"]();
    assert.equal(operation.host.core.st.promiseWaits.size, 1);
    assert.throws(
      () => operation.host.imports["hd:rt"].block(),
      /a pending package host Promise requires WebAssembly JSPI/,
    );
    await Promise.resolve();
    assert.equal(operation.host.imports["hd:rt"].block(), 1);
    assert.equal(operation.host.core.st.promiseWaits.size, 0);
    assert.equal(operation.finish(id), "resolved");
    readyPromise = false;
    for (let i = 0; i < 10; i++) {
      operation.target["wait.start"]();
    }
    assert.equal(operation.host.core.st.promiseWaits.size, 10);
    const first = operation.host.core.st.promiseWaits.values().next().value;
    operation.host.imports["hd:rt"].abort(first);
    assert.equal(operation.host.core.st.promiseWaits.size, 9);
  } finally {
    operation.host.close();
  }
  assert.equal(operation.host.core.st.promiseWaits.size, 0);

  let probes = 0;
  const polled = operationHost((context: Dynamic) =>
    context.pending(
      () => ++probes >= 2,
      () => "probe",
    ),
  );
  try {
    const [, id] = polled.target["wait.start"]();
    assert.equal(polled.host.core.st.promiseWaits.size, 0);
    assert.equal(polled.host.imports["hd:rt"].block(), 1);
    assert.equal(polled.finish(id), "probe");
  } finally {
    polled.host.close();
  }
});

test("notified package calls do linear probe work and ignore unrelated readiness", () => {
  for (const width of [1_000, 10_000]) {
    const notifications: (() => void)[] = [];
    let probes = 0,
      unsubscribed = 0;
    const operation = operationHost((context: Dynamic) =>
      context.pending(
        () => {
          probes++;
          return true;
        },
        () => "ready",
        null,
        null,
        (notify: () => void) => {
          notifications.push(notify);
          return () => {
            unsubscribed++;
          };
        },
      ),
    );
    try {
      const ids = Array.from({ length: width }, () => operation.target["wait.start"]()[1]);
      // A scan of pending operations would fail even without probing them.
      operation.host.core.st.ops[Symbol.iterator] = () => {
        throw new Error("pending map scanned");
      };
      operation.host.core.st.ops.values = () => {
        throw new Error("pending values scanned");
      };
      for (let i = width - 1; i >= 0; i--) {
        notifications[i]();
        notifications[i]();
        assert.equal(operation.host.imports["hd:rt"].block(), 1);
        const memory = operation.instance.exports["hd.x"] as WebAssembly.Memory;
        assert.equal(new DataView(memory.buffer).getInt32(0, true), ids[i]);
        assert.equal(operation.finish(ids[i]), "ready");
        notifications[i](); // An already delivered callback cannot revive it.
      }
      assert.equal(probes, width);
      assert.equal(unsubscribed, width);
      assert.equal(operation.host.core.st.ops.size, 0);
    } finally {
      operation.host.close();
    }
  }
});

for (const end of ["abort", "close", "deliver"]) {
  test(`a readiness subscription is released once on ${end}`, () => {
    let notify!: () => void;
    let released = 0,
      aborted = 0;
    const operation = operationHost((context: Dynamic) =>
      context.pending(
        () => true,
        () => "result",
        () => {
          aborted++;
        },
        null,
        (ready: () => void) => {
          notify = ready;
          ready(); // Notification during registration must not get lost.
          return () => {
            released++;
          };
        },
      ),
    );
    try {
      const [, id] = operation.target["wait.start"]();
      if (end === "deliver") {
        assert.equal(operation.host.imports["hd:rt"].block(), 1);
        assert.equal(operation.finish(id), "result");
      } else if (end === "abort") {
        operation.host.imports["hd:rt"].abort(id);
      } else {
        operation.host.close();
      }
      notify();
      assert.equal(released, 1);
      assert.equal(aborted, end === "deliver" ? 0 : 1);
      assert.equal(operation.host.core.st.ops.size, 0);
    } finally {
      operation.host.close();
    }
    assert.equal(released, 1);
  });
}

test("pollable package operations retain results until checked delivery", () => {
  let ready = false,
    computed = 0,
    delivered = 0,
    aborted = 0;
  const operation = operationHost((context: Dynamic) =>
    context.pending(
      () => ready,
      () => {
        computed++;
        return "computed";
      },
      () => {
        aborted++;
      },
      () => {
        delivered++;
        return "delivered";
      },
    ),
  );
  try {
    const [state, id] = operation.target["wait.start"]();
    assert.equal(state, 1);
    assert.equal(operation.host.core.st.ops.get(id).poll(), false);
    assert.throws(() => operation.finish(id), /not pending/);
    ready = true;
    assert.equal(operation.host.imports["hd:rt"].block(), 1);
    assert.equal(computed, 1);
    assert.equal(delivered, 0);
    assert.equal(operation.finish(id), "delivered");
    assert.equal(delivered, 1);
    assert.equal(operation.host.core.st.ops.size, 0);
    assert.throws(() => operation.finish(id), /not pending/);
  } finally {
    operation.host.close();
  }
  assert.equal(aborted, 0);
});

test("failed subscription registration cancels the call without retaining an operation", () => {
  for (const subscribe of [
    () => {
      throw new Error("subscription failed");
    },
    () => 42,
  ]) {
    let aborted = 0;
    const operation = operationHost((context: Dynamic) =>
      context.pending(
        () => true,
        () => "result",
        () => {
          aborted++;
        },
        null,
        subscribe,
      ),
    );
    try {
      assert.throws(
        () => operation.target["wait.start"](),
        /provider callback threw|subscription must return/,
      );
      assert.equal(aborted, 1);
      assert.equal(operation.host.core.st.ops.size, 0);
    } finally {
      operation.host.close();
    }
  }
});

test("a callback cannot requeue another operation already owned by its completion batch", (context) => {
  context.mock.method(performance, "now", () => 100);
  const notifications: (() => void)[] = [];
  let computed = 0;
  const operation = operationHost((providerContext: Dynamic) =>
    providerContext.pending(
      () => true,
      () => {
        computed++;
        notifications[1]();
        return "result";
      },
      null,
      null,
      (notify: () => void) => {
        notifications.push(notify);
      },
    ),
  );
  try {
    const ids = [operation.target["wait.start"]()[1], operation.target["wait.start"]()[1]];
    for (const notify of notifications) {
      notify();
    }
    assert.equal(operation.host.imports["hd:rt"].block(), 2);
    for (const id of ids) {
      assert.equal(operation.finish(id), "result");
    }
    const [, clock] = operation.host.imports["hd:Clock"]["sleep.start"](0n);
    assert.equal(operation.host.imports["hd:rt"].block(), 1);
    const memory = operation.instance.exports["hd.x"] as WebAssembly.Memory;
    assert.equal(new DataView(memory.buffer).getInt32(0, true), clock);
    operation.host.imports["hd:Clock"]["sleep.finish"](clock);
    assert.equal(computed, 2);
  } finally {
    operation.host.close();
  }
});

test("a failing unsubscribe still cancels the undelivered resource once", () => {
  let aborted = 0;
  const operation = operationHost((context: Dynamic) =>
    context.pending(
      () => false,
      () => "result",
      () => {
        aborted++;
      },
      null,
      () => () => {
        throw new Error("unsubscribe failed");
      },
    ),
  );
  try {
    const [, id] = operation.target["wait.start"]();
    assert.throws(
      () => operation.host.imports["hd:rt"].abort(id),
      /provider callback threw.*unsubscribe failed/,
    );
    assert.equal(aborted, 1);
    assert.equal(operation.host.core.st.ops.size, 0);
  } finally {
    operation.host.close();
  }
  assert.equal(aborted, 1);
});

test("instance close cancels all calls even when an unsubscribe fails", () => {
  let aborted = 0;
  const operation = operationHost((context: Dynamic) =>
    context.pending(
      () => false,
      () => "result",
      () => {
        aborted++;
      },
      null,
      () => () => {
        throw new Error("unsubscribe failed");
      },
    ),
  );
  operation.target["wait.start"]();
  operation.target["wait.start"]();
  assert.throws(() => operation.host.close(), /unsubscribe failed/);
  assert.equal(aborted, 2);
  assert.equal(operation.host.core.st.ops.size, 0);
  operation.host.close();
  assert.equal(aborted, 2);
});

test("aborting a ready package operation cancels its undelivered resource once", () => {
  let computed = 0,
    delivered = 0,
    aborted = 0,
    signal: AbortSignal;
  const operation = operationHost((context: Dynamic) => {
    signal = context.signal;
    return context.pending(
      () => true,
      () => {
        computed++;
        return "held";
      },
      () => {
        assert.equal(signal.aborted, true);
        aborted++;
      },
      () => {
        delivered++;
        return "taken";
      },
    );
  });
  try {
    const [, id] = operation.target["wait.start"]();
    assert.equal(operation.host.imports["hd:rt"].block(), 1);
    assert.equal(computed, 1);
    operation.host.imports["hd:rt"].abort(id);
    assert.equal(aborted, 1);
    assert.equal(delivered, 0);
    assert.throws(() => operation.finish(id), /not pending/);
    assert.equal(operation.host.core.st.ops.size, 0);
  } finally {
    operation.host.close();
  }
  assert.equal(aborted, 1);
});

test("package close cancels pollable work and preserves the original core factory", () => {
  let aborted = 0,
    instanceSignal!: AbortSignal;
  const operation = operationHost((context: Dynamic) => {
    instanceSignal = context.instanceSignal;
    return context.pending(
      () => false,
      () => {
        throw new Error("not ready");
      },
      () => {
        assert.equal(context.signal.aborted, true);
        aborted++;
      },
    );
  });
  operation.target["wait.start"]();
  operation.host.close();
  operation.host.close();
  assert.equal(aborted, 1);
  assert.equal(instanceSignal.aborted, true);
  assert.equal(operation.host.core.st.ops.size, 0);
  const shared = operationHost(() =>
    pendingOperation(
      () => true,
      () => "same core",
      () => {},
    ),
  );
  try {
    const [, id] = shared.target["wait.start"]();
    assert.equal(shared.host.imports["hd:rt"].block(), 1);
    assert.equal(shared.finish(id), "same core");
  } finally {
    shared.host.close();
  }
});

test("a failed pollable delivery is a contract failure with cleanup still owned", () => {
  let aborted = 0;
  const operation = operationHost((context: Dynamic) =>
    context.pending(
      () => true,
      () => "held",
      () => {
        aborted++;
      },
      () => {
        throw new Error("delivery failed");
      },
    ),
  );
  try {
    const [, id] = operation.target["wait.start"]();
    operation.host.imports["hd:rt"].block();
    assert.throws(() => operation.finish(id), /provider callback threw.*delivery failed/);
    assert.equal(operation.host.core.st.ops.size, 1);
  } finally {
    operation.host.close();
  }
  assert.equal(aborted, 1);
});

test("synchronous package methods cannot create or retain pending work", () => {
  const context = operationHost(
    (context: Dynamic) =>
      context.pending(
        () => true,
        () => "value",
      ),
    { suspends: false },
  );
  try {
    assert.throws(() => context.target.wait(), /non-suspending.*pending operation/);
  } finally {
    context.host.close();
  }
  let aborted = 0;
  const direct = operationHost(
    () =>
      pendingOperation(
        () => false,
        () => "value",
        () => {
          aborted++;
        },
      ),
    { suspends: false },
  );
  try {
    assert.throws(() => direct.target.wait(), /non-suspending.*pending operation/);
  } finally {
    direct.host.close();
  }
  assert.equal(aborted, 1);
});

test("pollable callback failures preserve cancellation ownership", () => {
  for (const stage of ["poll", "done", "invalid readiness"]) {
    let aborted = 0;
    const operation = operationHost((context: Dynamic) =>
      context.pending(
        () => {
          if (stage === "poll") {
            throw new Error("probe failed");
          }
          return stage === "invalid readiness" ? 1 : true;
        },
        () => {
          throw new Error("result failed");
        },
        () => {
          assert.equal(context.signal.aborted, true);
          aborted++;
        },
      ),
    );
    try {
      operation.target["wait.start"]();
      assert.throws(() => operation.host.imports["hd:rt"].block(), HostContract);
      assert.equal(operation.host.core.st.ops.size, 1);
    } finally {
      operation.host.close();
    }
    assert.equal(aborted, 1);
  }
});

test("pollable factories validate callbacks before registering work", () => {
  for (const args of [
    [],
    [true, () => "value"],
    [() => true, null],
    [() => true, () => "value", 1],
    [() => true, () => "value", null, 1],
  ]) {
    const operation = operationHost((context: Dynamic) => context.pending(...args));
    try {
      assert.throws(() => operation.target["wait.start"](), HostContract);
      assert.equal(operation.host.core.st.ops.size, 0);
    } finally {
      operation.host.close();
    }
  }
});

// Public provider methods obtain this view through their real call context;
// none of these controls reads private host state or a compiler cache path.
function httpContext(grants: Dynamic): Dynamic {
  let policy: Dynamic;
  const operation = operationHost(
    (context: Dynamic) => {
      policy = context.http;
      return "policy observed";
    },
    { suspends: false, grants },
  );
  operation.target.wait();
  return { ...operation, policy };
}

test("package context Http coverage preserves the runtime's deny, true and scoped policy", () => {
  for (const grants of [
    { Http: false },
    { Http: true },
    { Http: ["allowed.test:443", "*.example.test", "[::1]:8443"] },
    {},
  ]) {
    const { host, policy } = httpContext(grants);
    try {
      for (const [name, port] of [
        ["allowed.test", 443],
        ["allowed.test", 80],
        ["denied.test", 443],
        ["sub.example.test", 8443],
        ["::1", 8443],
      ]) {
        assert.equal(policy.coversHost(name, port), host.grant.coversHost("Http", name, port));
      }
      assert.equal(
        policy.coversHost("denied.test", 443),
        grants.Http === true || grants.Http === undefined,
      );
    } finally {
      host.close();
    }
  }
});

test("package context Http coverage uses the same core grant object and fixed Http key", () => {
  const { host, policy } = httpContext({ Http: ["allowed.test:443"], Process: true });
  const calls: Dynamic[] = [];
  const original = host.grant.coversHost;
  host.grant.coversHost = (key: string, name: string, port: number) => {
    calls.push([key, name, port]);
    return original(key, name, port);
  };
  try {
    assert.equal(policy.coversHost("allowed.test", 443), true);
    assert.equal(policy.coversHost("denied.test", 443, "Process"), false);
    assert.deepEqual(calls, [
      ["Http", "allowed.test", 443],
      ["Http", "denied.test", 443],
    ]);
    assert.deepEqual(Object.keys(policy).sort(), ["coversHost", "isAsciiUrl", "writtenHost"]);
  } finally {
    host.close();
  }
});

test("package context Http policy is frozen and supplies the public raw URL helpers", () => {
  const { host, policy } = httpContext({ Http: false });
  try {
    assert.equal(Object.isFrozen(policy), true);
    assert.equal(
      Reflect.set(policy, "coversHost", () => true),
      false,
    );
    assert.equal(Reflect.set(policy, "grant", {}), false);
    assert.equal(policy.coversHost("denied.test", 443), false);
    assert.equal(policy.isAsciiUrl, isAsciiUrl);
    assert.equal(policy.writtenHost, writtenHost);
    assert.equal(policy.isAsciiUrl("https://%65vil.test/"), false);
    assert.equal(policy.isAsciiUrl("https://bücher.test/"), false);
    assert.equal(policy.writtenHost("HTTP://127.1:80/path"), "127.1");
  } finally {
    host.close();
  }
});

test("package contexts cannot silently create a missing Http policy service", () => {
  const original = operationHost(() => "unused", { suspends: false });
  const packageRuntime = createPackageRuntime(
    { put: () => 0 },
    { module: original.module, grants: { "pkg.Source": true } },
  );
  try {
    const imports = packageRuntime.bind(
      original.contract,
      [
        {
          module: original.moduleName,
          handle: false,
          methods: [
            { name: "wait", member: "wait", wait: "never", params: [], result: packageRuntime.str },
          ],
        },
      ],
      [
        {
          identity: original.identity,
          module: original.moduleName,
          contract: original.contract,
          implementation: {
            wait(context: Dynamic) {
              return context.http.coversHost("any.test", 443) ? "allowed" : "denied";
            },
          },
        },
      ],
    );
    assert.throws(
      () => imports[original.moduleName].wait(),
      /the host does not provide HTTP policy services/,
    );
  } finally {
    packageRuntime.close();
    original.host.close();
  }
});

test("package contexts cannot silently create a missing Console policy service", () => {
  const original = operationHost(() => "unused", { suspends: false });
  const packageRuntime = createPackageRuntime(
    { put: () => 0 },
    { module: original.module, grants: { "pkg.Source": true } },
  );
  try {
    const imports = packageRuntime.bind(
      original.contract,
      [
        {
          module: original.moduleName,
          handle: false,
          methods: [
            { name: "wait", member: "wait", wait: "never", params: [], result: packageRuntime.str },
          ],
        },
      ],
      [
        {
          identity: original.identity,
          module: original.moduleName,
          contract: original.contract,
          implementation: {
            wait(context: Dynamic) {
              return context.console.allows() ? "allowed" : "denied";
            },
          },
        },
      ],
    );
    assert.throws(
      () => imports[original.moduleName].wait(),
      /the host does not provide Console policy services/,
    );
  } finally {
    packageRuntime.close();
    original.host.close();
  }
});

test("one runtime shares its immutable Http view between provider contexts", () => {
  const views: Dynamic[] = [];
  const operation = operationHost(
    (context: Dynamic) => {
      views.push(context.http);
      assert.equal(Reflect.set(context, "http", {}), false);
      assert.equal(
        Reflect.defineProperty(context, "http", { value: { coversHost: () => true } }),
        false,
      );
      assert.equal(Reflect.deleteProperty(context, "http"), false);
      assert.equal(context.http, views.at(-1));
      return "same policy";
    },
    { suspends: false, grants: { Http: false } },
  );
  try {
    operation.target.wait();
    operation.target.wait();
    assert.equal(views.length, 2);
    assert.equal(views[0], views[1]);
  } finally {
    operation.host.close();
  }
});

test("a caller cannot override the context policy with an unrelated env service", () => {
  let policy: Dynamic;
  const forged = {
    coversHost: () => true,
    isAsciiUrl: () => true,
    writtenHost: () => "allowed.test",
  };
  const operation = operationHost(
    (context: Dynamic) => {
      policy = context.http;
      return "fixed policy";
    },
    { suspends: false, grants: { Http: false }, extraEnv: { http: forged } },
  );
  try {
    operation.target.wait();
    assert.notEqual(policy, forged);
    assert.equal(policy.coversHost("denied.test", 443), false);
  } finally {
    operation.host.close();
  }
});

test("a recursive codec reads and writes a 1,000,000-deep value through one explicit stack", () => {
  const codecs = runtime();
  const end = { tag: "End", fields: {} };
  // `Node` with a reference under every container form, and `Twig`, a
  // nested recursive record reaching back to `Node`.
  const node = codecs.rec(0, (self: Dynamic) =>
    codecs.enumeration([
      ["End", []],
      ["Next", [["next", self]]],
      ["Many", [["items", codecs.list(self)]]],
      ["Maybe", [["at", codecs.option(self)]]],
      ["Pair", [["pair", codecs.tuple([self, codecs.int(32, true)])]]],
      ["Keyed", [["map", codecs.map(codecs.str, self)]]],
      ["Either", [["either", codecs.result(self, codecs.str)]]],
      [
        "Inner",
        [
          [
            "inner",
            codecs.rec(1, (twig: Dynamic) =>
              codecs.record([
                ["up", codecs.option(self)],
                ["kids", codecs.list(twig)],
              ]),
            ),
          ],
        ],
      ],
    ]),
  );
  const wrap: ((below: Dynamic) => Dynamic)[] = [
    (below) => ({ tag: "Next", fields: { next: below } }),
    (below) => ({ tag: "Many", fields: { items: [below] } }),
    (below) => ({ tag: "Maybe", fields: { at: below } }),
    (below) => ({ tag: "Pair", fields: { pair: [below, 7] } }),
    (below) => ({ tag: "Keyed", fields: { map: new Map([["k", below]]) } }),
    (below) => ({ tag: "Either", fields: { either: { ok: true, value: below } } }),
    (below) => ({ tag: "Inner", fields: { inner: { up: below, kids: [] } } }),
  ];
  // Each form's child, by tag; `End` has none.
  const belowOf: Record<string, (fields: Dynamic) => Dynamic> = {
    Next: (fields) => fields.next,
    Many: (fields) => fields.items[0],
    Maybe: (fields) => fields.at,
    Pair: (fields) => fields.pair[0],
    Keyed: (fields) => fields.map.get("k"),
    Either: (fields) => fields.either.value,
    Inner: (fields) => fields.inner.up,
  };
  // The levels of a decoded value, walked with a stack of its own.
  const levels = (value: Dynamic): number => {
    let count = 0;
    for (const stack = [value]; stack.length > 0; count++) {
      const item = stack.pop();
      const { tag, fields } = item;
      const below = belowOf[tag]?.(fields);
      if (below !== undefined) {
        stack.push(below);
      }
    }
    return count;
  };
  // The first form at the full depth; the rest at a tenth, still far past
  // the depth a native recursion reaches.
  for (const [form, step] of wrap.entries()) {
    const depth = form === 0 ? 1_000_000 : 100_000;
    let value: Dynamic = end;
    for (let level = 0; level < depth; level++) {
      value = step(value);
    }
    assert.equal(levels(roundTrip(node, value)), depth + 1, `form ${form}`);
  }
  // A failure part way leaves no value on the cycle path: the same root
  // encodes once its bad leaf is fixed.
  const bad: Dynamic = { tag: "Bogus", fields: {} };
  const root = wrap[0](wrap[1](bad));
  assert.throws(() => encode(node, root), /unknown enum variant/);
  bad.tag = "End";
  assert.equal(levels(roundTrip(node, root)), 3);
  // A value on its own path is a cycle; one shared by two siblings is not.
  const loop: Dynamic = { tag: "Next", fields: {} };
  loop.fields.next = loop;
  assert.throws(() => encode(node, loop), /boundary-cycle/);
  const shared = wrap[0](end);
  const twice = { tag: "Many", fields: { items: [shared, shared] } };
  assert.equal(roundTrip(node, twice).fields.items.length, 2);
});
