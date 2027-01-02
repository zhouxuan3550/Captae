// keyedCache.ts 的单测：确保单条素材的波形/胶片条/字幕更新只通知该 key 订阅者，不波及其他卡片
import assert from "node:assert/strict";
import { test } from "node:test";
import { createKeyedCache } from "./keyedCache.ts";

test("单 key 更新只唤醒目标订阅者，不波及邻居", () => {
  const c = createKeyedCache();
  let hitsA = 0;
  let hitsB = 0;
  const offA = c.subscribeKey("1:32", () => hitsA++);
  const offB = c.subscribeKey("2:32", () => hitsB++);

  c.set("1:32", "loading");
  c.set("1:32", [0.2, 0.8]);
  assert.equal(hitsA, 2);
  assert.equal(hitsB, 0);
  assert.deepEqual(c.get("1:32"), [0.2, 0.8]);
  assert.equal(c.get("2:32"), undefined);

  offA();
  c.set("1:32", "err");
  assert.equal(hitsA, 2);
  offB();
});

test("drop 按前缀清理并仅通知命中的 key", () => {
  const c = createKeyedCache();
  let hits1 = 0;
  let hits2 = 0;
  c.subscribeKey("10:8", () => hits1++);
  c.subscribeKey("20:8", () => hits2++);
  c.set("10:8", ["a"]);
  c.set("20:8", ["b"]);
  assert.equal(hits1, 1);
  assert.equal(hits2, 1);

  c.drop("10:");
  assert.equal(c.get("10:8"), undefined);
  assert.deepEqual(c.get("20:8"), ["b"]);
  assert.equal(hits1, 2);
  assert.equal(hits2, 1);

  // 空前缀清空全部（如 forgetSubInfo()）
  c.drop("");
  assert.equal(c.get("20:8"), undefined);
  assert.equal(hits2, 2);
});
