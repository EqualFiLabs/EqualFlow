import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [checkout, output] = process.argv.slice(2);
if (!checkout || !output) throw new Error("usage: node scripts/statics-vectors.mjs SDK_CHECKOUT OUTPUT");
const revision = "20f9624be4f4db45adf1b201269604fc406ec99b";
const actual = execFileSync("git", ["-C", checkout, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
if (actual !== revision) throw new Error("SDK checkout does not match the pinned revision");
const root = pathToFileURL(resolve(checkout, "dist") + "/");
const sdk = await import(new URL("index.js", root));
const basket = await import(new URL("basket-wallet.js", root));
const conversions = await import(new URL("basket-conversion.js", root));
const credit = await import(new URL("basket-credit-conversion.js", root));
const shared = await import(new URL("basket-conversion-shared.js", root));
const packed = await import(new URL("packed-basket-amounts.js", root));

const address = n => "0x" + n.toString(16).padStart(40, "0");
const quote = address(100);
const receiver = address(101);
const zero = address(0);
const hook = address(102);
const basketToken = address(103);
const zeroHash = "0x" + "00".repeat(32);
const shares = 9n * 10n ** 18n;
const basketId = 72n;
const loan = 0n;
const key = (a, b, hooks, fee = 3000, tickSpacing = 60) => ({
  currency0: a < b ? a : b,
  currency1: a < b ? b : a,
  fee, tickSpacing, hooks,
});
const conversionPool = key(quote, basketToken, hook, 0, 1);
const poolId = shared.conversionPoolId(conversionPool);
const cases = Array.from({ length: 16 }, (_, index) => {
  const count = index + 1;
  const maximums = Array.from({ length: count }, (_, asset) => (1n << BigInt(index * 8)) + BigInt(asset));
  const impaired = [...maximums];
  impaired[0] = 0n;
  const routes = Array.from({ length: count }, (_, asset) => ({
    currencies: [quote, address(asset + 1)],
    pools: [key(quote, address(asset + 1), zero)],
    hookData: ["0x"],
  }));
  // The last leg can be the quote token itself, with no swap.
  if (count > 1) routes[count - 1] = { currencies: [quote], pools: [], hookData: [] };
  const expectedPresetHash = conversions.hashBasketConversionRoutes(routes);
  const request = {
    deadline: 1_800_000_072n,
    limit: 12_345_678n,
    routeLimits: packed.packBasketAmounts(maximums),
    expectedPresetHash,
    routes: [],
  };
  const positions = [...new Set([0, Math.floor(count / 2), count])];
  const mask = basket.buildBasketHolderRewardMask(positions, count);
  const row = {
    count, routes, positions, mask, maximums, impaired, request, expectedPresetHash,
    mint: sdk.buildMintCall(basketId, shares, receiver, maximums),
    redeem: sdk.buildRedeemCall(basketId, shares, receiver, maximums),
    impaired_redeem: sdk.buildRedeemImpairedCall(basketId, shares, receiver, impaired),
    compact_extend: basket.buildExtendCall(loan, maximums),
    claim: basket.buildClaimBasketHolderRewardsCall(basketId, mask, count),
    buy: conversions.buildBasketConversionZapCall("buy", poolId, shares, receiver, request),
    sell: conversions.buildBasketConversionZapCall("sell", poolId, shares, receiver, request),
    borrow: credit.buildBorrowToQuoteCall(poolId, shares, request),
    extend: credit.buildExtendWithQuoteCall(poolId, loan, request),
    repay: credit.buildRepayWithQuoteCall(poolId, loan, request),
  };
  if (count === 2) {
    const bridge = address(104);
    const asset = routes[0].currencies[1];
    const multiHop = { currencies: [quote, bridge, asset], pools: [
      key(quote, bridge, address(105), 500, -10),
      key(bridge, asset, zero),
    ], hookData: ["0x123456", "0xaa".padEnd(2 + 2 * 33, "0")] };
    const inline = { ...request, expectedPresetHash: zeroHash, routes: [multiHop, routes[1]] };
    row.inline = inline;
    row.inline_buy = conversions.buildBasketConversionZapCall("buy", poolId, shares, receiver, inline);
    row.inline_sell = conversions.buildBasketConversionZapCall("sell", poolId, shares, receiver, inline);
    const impairedRepay = {
      ...inline,
      routeLimits: packed.packBasketAmounts(impaired),
      routes: [{ currencies: [], pools: [], hookData: [] }, routes[1]],
    };
    row.impaired_repay = impairedRepay;
    row.impaired_repay_call = credit.buildRepayWithQuoteCall(poolId, loan, impairedRepay);
    for (const buying of [true, false]) {
      const bounds = {
        maxQuoteIn: buying ? request.limit : 0n,
        minQuoteOut: buying ? 0n : request.limit,
        minBasketOut: buying ? shares : 0n,
        deadline: request.deadline,
      };
      row[buying ? "router_buy" : "router_sell"] = conversions.buildBasketConversionRouterCall(
        poolId, [{ key: conversionPool, params: {
          zeroForOne: buying,
          amountSpecified: buying ? shares : -shares,
          sqrtPriceLimitX96: buying ? 4295128740n : 1461446703485210103287273052203988822378723970341n,
        }, data: conversions.encodeBasketConversionRequest(request) }], buying ? 0n : shares, bounds,
      );
    }
  }
  return row;
});
const widths = Array.from({ length: 32 }, (_, index) => {
  const maximum = index === 31 ? (1n << 256n) - 1n : 1n << BigInt(index * 8);
  const amounts = [0n, maximum, maximum - 1n];
  return { amounts, bytes: packed.packBasketAmounts(amounts) };
});
const digest = createHash("sha256");
let rewardMaskCount = 0;
for (let count = 1; count <= 16; count++) {
  for (let mask = 1; mask < 2 ** (count + 1); mask++) {
    digest.update(Buffer.from(basket.buildClaimBasketHolderRewardsCall(basketId, mask, count).slice(2), "hex"));
    rewardMaskCount++;
  }
}
const rewardMaskDigest = "0x" + digest.digest("hex");
writeFileSync(output, JSON.stringify(
  { revision, receiver, basketId, loan, shares, poolId, conversionPool, cases, widths, rewardMaskCount, rewardMaskDigest },
  (name, value) => typeof value === "bigint" ? value.toString() : value,
  2,
).replaceAll('"tickSpacing":', '"tick_spacing":').replaceAll('"hookData":', '"hook_data":')
 .replaceAll('"routeLimits":', '"route_limits":').replaceAll('"expectedPresetHash":', '"expected_preset_hash":') + "\n");
