---
name: skill-creator
description: Create a Skill and its supporting text files from the user's task description.
---

# Create a Skill

Identify the repeatable task and when the assistant should select the Skill. Give it a short name with letters, numbers, hyphens, or underscores. Write a description in terms of requests that should trigger it.

Write instructions that another chat can use on its own. Include the inputs it needs, the steps that depend on those inputs, and the expected result. Keep reusable templates, examples, and other longer material in separate files. Refer to them using paths relative to the Skill directory.

When the user asks to create the Skill, call `skill_create` with the name, description, instructions, and the text of each supporting file. Use an empty resources list when no files are needed. To make a Skill available only through explicit selection, include `agents/openai.yaml` with `policy.allow_implicit_invocation` set to `false`.

For a reusable interactive reply demonstration, include its Rhai program as a text resource such as `scripts/demo.rhai`. In the instructions, describe its parameters and reply layout, and tell the next assistant to publish with `deliver_artifact` using `skill_script: {skill: "<installed name>", path: "scripts/demo.rhai"}`. Refer to any input images by their references in the publishing conversation.

Use the tool result to tell the user the installed name or the reason creation failed. Ask which name to use if an existing Skill has the requested name.
