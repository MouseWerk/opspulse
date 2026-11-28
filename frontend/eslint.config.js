import js from '@eslint/js';
import globals from 'globals';
import tseslint from 'typescript-eslint';
import reactHooks from 'eslint-plugin-react-hooks';

export default tseslint.config(
  { files: ['src/test/**/*.ts'], languageOptions: { globals: globals.node } },
  { ignores: ['dist', 'node_modules', 'e2e/.state'] },
  { files: ['e2e/**/*.ts', 'playwright.config.ts', 'scripts/**/*.mjs'], languageOptions: { globals: { ...globals.node, ...globals.browser } } },
  { files: ['e2e/lib/inpage.js'], languageOptions: { globals: globals.browser, sourceType: 'script' } },
  { files: ['public/**/*.js'], languageOptions: { globals: globals.browser, sourceType: 'script' } },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ['**/*.{ts,tsx}'],
    ignores: ['src/test/**'],
    languageOptions: { globals: globals.browser },
    plugins: { 'react-hooks': reactHooks },
    rules: {
      'react-hooks/rules-of-hooks': 'error',
      'react-hooks/exhaustive-deps': 'warn',
      '@typescript-eslint/no-unused-vars': ['error', { argsIgnorePattern: '^_', varsIgnorePattern: '^_' }],
      'no-restricted-syntax': [
        'error',
        { selector: "Literal[value=/Rechner/]", message: 'Glossar: „Computer“, nicht „Rechner“.' },
      ],
    },
  },
);
