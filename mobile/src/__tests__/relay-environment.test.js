/**
 * Smoke tests for the mobile Relay environment configuration.
 * These run in plain Node (no React Native runtime required).
 */

describe('mobile Relay config', () => {
  it('relay.config.json points at the correct schema path', () => {
    const config = require('../../relay.config.json');
    expect(config.schema).toBe('../backend/schema.graphql');
  });

  it('relay.config.json sets artifactDirectory correctly', () => {
    const config = require('../../relay.config.json');
    expect(config.artifactDirectory).toBe('./src/__generated__');
  });

  it('relay.config.json uses TypeScript language', () => {
    const config = require('../../relay.config.json');
    expect(config.language).toBe('typescript');
  });
});
