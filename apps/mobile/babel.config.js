module.exports = function (api) {
  api.cache(true);
  return {
    presets: ["babel-preset-expo"],
    // Reanimated 4.x: worklets plugin is pulled in automatically by
    // babel-preset-expo — no extra plugin entry needed.
  };
};
