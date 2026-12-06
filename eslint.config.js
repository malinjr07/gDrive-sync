import js from "@eslint/js";
import globals from "globals";

export default [
  { ignores: ["dist/**", "node_modules/**", "src-tauri/**", "target/**"] },
  js.configs.recommended,
  {
    files: ["ui/**/*.js", "ui-isolation/**/*.js"],
    languageOptions: { ecmaVersion: 2022, sourceType: "module", globals: { ...globals.browser } },
    rules: {
      "no-unused-vars": ["error", { argsIgnorePattern: "^_" }],
      eqeqeq: "error",
      "no-eval": "error",
      "no-implied-eval": "error",
      "no-new-func": "error",
      // SEC-007: no HTML injection sinks; build DOM nodes and set textContent instead.
      "no-restricted-properties": [
        "error",
        { property: "innerHTML", message: "Use textContent / DOM nodes (SEC-007)." },
        { property: "outerHTML", message: "Use textContent / DOM nodes (SEC-007)." },
        { property: "insertAdjacentHTML", message: "Use DOM nodes (SEC-007)." },
      ],
      "no-restricted-syntax": [
        "error",
        { selector: "CallExpression[callee.object.name='document'][callee.property.name='write']", message: "No document.write (SEC-007)." },
      ],
    },
  },
  {
    files: ["ui/tests/**/*.js"],
    languageOptions: { globals: { ...globals.browser, ...globals.node } },
    rules: { "no-restricted-properties": "off" },
  },
];
