// React Native's own test values say the person doubled their text size. Tests
// start from the usual size; a test of large text sets its own.
const { Dimensions } = require("react-native");

const usual = (name) => ({ ...Dimensions.get(name), fontScale: 1 });
Dimensions.set({ window: usual("window"), screen: usual("screen") });
