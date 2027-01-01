# Nimbeam settings

Open **Settings → About → config.json** to edit the file or reveal it in Finder. Changes normally appear within a second, even with Settings open. Start with `{}` for the defaults or try this example.

```json
{
  "agents": ["codex"],
  "prefs": {
    "theme": "dark",
    "text_size": 16,
    "send_with_cmd": true
  }
}
```

You can also ask an agent to change settings or build a workflow. Nimbeam shows you each change first.

The file lives in Nimbeam’s data folder. Set `NIMBEAM_HOME` to choose another location.

| System | Default path |
| --- | --- |
| macOS | `~/Library/Application Support/Nimbeam/config.json` |
| Linux | `$XDG_STATE_HOME/Nimbeam/config.json` or `~/.local/state/Nimbeam/config.json` |
| Windows | `%LOCALAPPDATA%\Nimbeam\config.json` |

Settings → Storage moves the conversations with their pictures and media to another folder. The settings and accounts stay in the data folder, and `storage.json` there names the other folder.

Use a regular UTF-8 JSON file up to 1 MiB. All top-level fields are optional. On first use without a file, Nimbeam enables agents used in existing threads. Agent names, themes and permission modes accept any letter case. Nimbeam writes them in lower case.

Nimbeam saves all known fields in a fixed order and preserves unknown fields. If you edit different settings in both places, Nimbeam combines the changes. If both change the same field, the Settings choice wins and Nimbeam tells you. Each array counts as one field.

An invalid value falls back to its default. If the JSON cannot be parsed, Nimbeam points to the line and pauses saves. Fix the file to resume, or choose **Restore last good** in About to replace it with the last working settings and the changes made since then. Nimbeam keeps `config.json.last-good` for recovery across restarts. If there is no recovery copy, it uses the initial settings.

## Fields

| Name | Type | Default | Purpose |
| --- | --- | --- | --- |
| `$schema` | string | Absent | Optional schema location for the editor. |
| `agents` | agent[] | `[]` | Agents enabled in Nimbeam. |
| `accounts` | account[] | `[]` | Extra accounts for installed agents. |
| `custom_agents` | custom agent[] | `[]` | Programs you added that speak the Agent Client Protocol. |
| `prefs` | object | `{}` | Window, conversation and notification preferences. |
| `choices` | choice[] | `[]` | Default model and effort for each agent. |
| `favourites` | choice[] | `[]` | Starred models. |
| `instructions` | string | `""` | What every agent is told in every folder. |
| `projects` | project[] | `[]` | Settings of single folders. |
| `templates` | template[] | `[]` | Saved prompts. |
| `workflows` | workflow[] | `[]` | Agent runs joined on a canvas. |
| `servers` | server[] | `[]` | MCP servers for all agents. |
| `appearance` | object | `{}` | Colours, fonts and measurements. |
| `pictures` | object | `{}` | Picture preferences. |
| `shortcuts` | object | `{}` | Keyboard shortcuts. |

Point `$schema` at a local copy of [config.schema.json](config.schema.json) for editor validation. Nimbeam only writes this field if you supplied it.

Agent names are `claude`, `codex`, `antigravity`, `opencode`, `gemini`, `copilot`, `grok`, `deepseek`, `workbuddy`, `kimi`, `qwen`, `qoder`, `trae`, `minimax`, `pi`. An added agent is called `custom` and its number, such as `custom7`.

## Accounts and model choices

| Name | Type | Default | Purpose |
| --- | --- | --- | --- |
| `accounts[].id` | integer | Required | Unique account number from 1 to 72057594037927934. Keep it unchanged to retain the account association. |
| `accounts[].agent` | string | Required | Agent that owns the account. |
| `accounts[].name` | string | Required | Account name shown in Nimbeam. |
| `custom_agents[].id` | integer | Required | Unique number from the same range, not used by an account. Keep it unchanged so that conversations still find the agent. |
| `custom_agents[].name` | string | Required | Name of up to 40 characters that no other agent has. |
| `custom_agents[].command` | string | Required | Command line that starts the program as an ACP agent, such as `goose acp`. |
| `custom_agents[].icon` | string | `""` | Picture for the agent. Relative paths start in the data folder. |
| `choices[].agent`, `favourites[].agent` | string | Required | Agent that offers the model. |
| `choices[].model`, `favourites[].model` | string | `""` | Model identifier. Empty leaves the choice to the agent. |
| `choices[].effort`, `favourites[].effort` | string | `""` | Effort level. Empty leaves the choice to the agent. |

## Projects, prompts and MCP servers

| Name | Type | Default | Purpose |
| --- | --- | --- | --- |
| `projects[].folder` | string | Required | Absolute path of the folder. |
| `projects[].name` | string | `""` | Name in the Timeline. An empty string uses the name of the folder. |
| `projects[].instructions` | string | `""` | What every agent is told in this folder, after the general `instructions`. |
| `projects[].commands` | object[] | `[]` | Commands with `name` and `command` for the play button. They run in your shell. |
| `projects[].setup` | string | `""` | Command line for new copies of the repository. It runs before the first prompt is sent. |
| `projects[].agent` | string or null | `null` | Agent for new threads. |
| `projects[].account` | integer or null | `null` | Account of that agent, `0` for the first one. No other account is used instead. `null` uses the usual one. |
| `projects[].mode` | string or null | `null` | Permission mode for new threads. `readonly`, `ask`, `auto`. |
| `templates[].name` | string | Required | Name to type after a slash. |
| `templates[].text` | string | Required | Text of the prompt. `{input}` marks where the caret goes. |
| `servers[].name` | string | Required | Unique name of letters, digits, `-` and `_`. `nimbeam` is reserved. |
| `servers[].command` | string | `""` | Command line that starts the server. |
| `servers[].url` | string | `""` | HTTP address of the server, in place of a command. |
| `servers[].env` | string[] | `[]` | Names of environment variables the command receives. |
| `servers[].token` | string | `""` | Name of the environment variable with the bearer token for the address. |
| `servers[].off` | boolean | `false` | Keep the server without using it. |

The setup command finds the original folder in `NIMBEAM_ORIGIN`, for example `cp "$NIMBEAM_ORIGIN/.env" . && npm install`.

Do not write secrets into this file. MCP servers only name the variables, and their values come from the environment of your login shell. On Windows they come from the environment Nimbeam was started with. For a folder on a host they come from the login shell there and are read when Nimbeam connects. Pi and threads in Read only do not use the servers.

## Workflows

| Name in `workflows[]` | Type | Default | Purpose |
| --- | --- | --- | --- |
| `name` | string | Required | Unique name in the menu of the prompt box. |
| `steps[].id` | integer | Required | Number that the links use, unique in the workflow. |
| `steps[].name` | string | `""` | Name of the step. An empty string shows the agent. |
| `steps[].agent` | string | Required | Agent that runs the step. |
| `steps[].account` | integer | None | Account of the agent, the `id` in `accounts[]` or `0` for the first one. Without it, the account of the chat runs the step if it is of the same agent, otherwise the one with the most prompts. |
| `steps[].model`, `steps[].effort` | string | `""` | An empty string leaves the choice to the agent. |
| `steps[].skills` | string[] | `[]` | Names of skills the agent is told to use. |
| `steps[].instructions` | string | `""` | What the step should do. |
| `steps[].chat` | boolean | `false` | Go on in the session of the chat. Only for one step that has no step before it. |
| `steps[].x`, `steps[].y` | integer | `0` | Place on the canvas. |
| `links[].from`, `links[].to` | integer | Required | The step `to` starts after the step `from`. |
| `links[].rounds` | integer | None | The most rounds of a loop, 1 through 99. A link that closes a loop needs it. |
| `links[].exact` | boolean | `false` | Run all rounds of the loop, without a decision after each of them. |
| `links[].session` | boolean | `false` | Go on in the session of the step `from`, with the model and effort of the step `to`. Both steps need the same agent. A session goes to one step. Name a `model` in both steps, since an agent may keep the last one of the session. |
| `links[].subagents` | integer | `0` | The most subagents the step `to` may use at the same time, 1 through 99. `0` allows none. |
| `links[].instructions` | string | `""` | What the step `to` is told when this link starts it, in addition to its own instructions. The link back of a loop tells it to the first step of each later round, in place of the links before it. |

A step gets your prompt and the results of the steps before it. After each round, the step at the end of a loop decides whether another one is needed, unless the link has `exact`. In later rounds each step goes on in its own session.

Steps that do not wait for each other run at the same time, each in its own copy of the project. A copy is a Git worktree with your uncommitted changes, but without ignored files. The setup command of the project runs in each new copy. Where the steps meet, their changes are merged, and at the end they are in your project as uncommitted changes and the copies are removed. A copy that has changed after its last merge stays, and the chat names its folder. If two steps change the same lines, the agent of one of them resolves the conflict in its copy. If it cannot, the step fails and names the files. Open the copy, resolve them and resume the run. Your project stays as it is until then.

These steps run one after another in the project folder if the folder is not in a Git repository, the repository has submodules or Git is older than 2.38. In Read only they run at the same time in the project folder.

A step may use subagents only if a link before it allows it. If several do, the highest number counts. In a later round of a loop, the link back sets the number for the first step. A step without a link before it is not limited. Claude and Codex get the number as a setting of their own, the other agents are only asked to keep it.

When the workflow has a single last step, the chat goes on in the session of that step.

```json
{
  "workflows": [
    {
      "name": "Build and review",
      "steps": [
        { "id": 1, "name": "Build", "agent": "codex", "effort": "high" },
        { "id": 2, "name": "Review", "agent": "claude", "model": "opus", "x": 264, "instructions": "List what is wrong." }
      ],
      "links": [
        { "from": 1, "to": 2 },
        { "from": 2, "to": 1, "rounds": 3 }
      ]
    }
  ]
}
```

## Preferences

| Name in `prefs` | Type | Default | Purpose |
| --- | --- | --- | --- |
| `theme` | string | `"system"` | Follow the system or choose light or dark windows. `system`, `light`, `dark`. |
| `text_size` | integer | `14` | Set conversation text to 12 through 18 points. |
| `split_diff` | boolean | `false` | Show changes side by side when the review is wide enough. |
| `folder` | string | `""` | Choose a folder for new threads. An empty string uses the last folder. |
| `mode` | string | `"ask"` | Choose the permission mode for new threads. Auto requires agent support. `readonly`, `ask`, `auto`. |
| `allow_bypass` | boolean | `false` | Offer Bypass for individual threads. It lets agents act without asking. |
| `computer` | boolean | `false` | Let agents see and operate the apps you allow in a thread. Turn it on in Settings → Threads, which also installs the driver. |
| `computer_browsers` | boolean | `false` | Let them also click and type in browsers. They can then act as you on every site you are signed in to. Turn it on in Settings → Threads. |
| `send_with_cmd` | boolean | `false` | Send with Command Return and use Return for a new line. |
| `suggest` | boolean | `true` | After a turn, let the agent of the open thread suggest the next prompt in the empty prompt box. Tab takes it. Each suggestion is a short request with the lowest effort of the model. |
| `editor` | string | `""` | Name the app for opening files and folders. An empty string uses the system default. |
| `proxy` | string | `""` | Address of the proxy for agents and Git, such as `http://127.0.0.1:7890` or `socks5://127.0.0.1:7891`. An empty string follows the variables of your shell, then the system. `off` uses none. Hosts over SSH use the same proxy. With an empty string, a proxy that the host has set itself comes first. |
| `end_with_connection` | boolean | `false` | End an agent over SSH when the connection to its host is lost. Otherwise it goes on there for up to a day and Nimbeam picks it up again. It applies to agents that start after the change. |
| `folded` | string[] | `[]` | Keep these folder paths collapsed in the Timeline. |
| `folded_threads` | integer[] | `[]` | Keep the forks of these threads collapsed in the Timeline. |
| `pins` | integer[] | `[]` | Order of the pinned threads. Pinned threads that are not listed come first. |
| `confirm_delete` | boolean | `true` | Ask before deleting threads or discarding changes. |
| `confirm_quit` | boolean | `true` | Ask before quitting while agents are running or cues wait. |
| `notify_asks` | boolean | `true` | Send a notification when an agent needs an answer. |
| `notify_ends` | boolean | `true` | Send a notification when work finishes or stops with an error. |
| `notify_pulls` | boolean | `true` | Watch the pull requests of threads through the GitHub CLI and send a notification for failed checks and new comments. |
| `resume_after_limit` | boolean | `false` | Continue a turn that a usage limit stopped when the limit resets, once for each turn. |
| `keep_awake` | boolean | `false` | Keep the computer awake while agents work and it is plugged in. The screen can still turn off. |
| `updates` | boolean | `true` | Ask GitHub for a new version of Nimbeam once an hour. Nothing is installed without a click. |
| `badge` | boolean | `true` | Show the unread thread count on the Dock icon. |
| `archive_after` | integer | `0` | Archive and compress threads that have not changed for so many days. Pinned, unread, snoozed and scheduled threads stay. `0` turns it off. |
| `phones` | boolean | `false` | Let paired phones connect to this computer over the network. Phones are paired in Settings → Devices. |
| `relay` | boolean | `false` | Let paired phones also connect from other networks, through a relay that cannot read anything. |
| `language` | string | `""` | `en`, `zh-Hans` or the name of a file in the folder `locales`, without `.json`. An empty string follows the system, with English for languages other than Chinese. See [Languages](#languages). |
| `relay_address` | string | `""` | Address of your own relay, such as `https://relay.example.com`. An empty string uses the one of Nimbeam. |
| `phones_choose` | boolean | `false` | Let paired phones look through the folders of this computer for a new task and turn on installed agents. |
| `delete_after` | integer | `0` | Permanently delete threads so many days after they were compressed in the archive. It only works together with `archive_after`. `0` keeps them. |
| `orchestra` | string | `"balanced"` | Choose the models for the parts of Orchestra by their scores. `balanced` also weighs price and age. `best`, `balanced`. |
| `orchestra_auto` | boolean | `false` | Start a score as soon as the conductor has written it. |

Older files may use `prefs.edits` instead of `prefs.mode`. The boolean values `true` and `false` select `ask` and `readonly` respectively.

## Languages

English and Simplified Chinese come with Nimbeam. Ask an agent to translate it into any other language, or choose **Settings → General → Language → Add**. Nimbeam splits the texts among several short runs of that agent, checks what they write, and shows the language as it grows. This takes about a minute.

Each language is a file in the folder `locales` of the data folder, such as `locales/fr.json`. You can also write it by hand. A language in use changes as soon as you save its file. The file `locales/zh-Hans.json` needs only the texts you want to change.

```json
{
  "name": "Français",
  "texts": {
    "Cancel": "Annuler",
    "After {days} days": "Après {days} jours"
  }
}
```

The keys are the English texts, all of which are in [texts.json](../crates/nimbeam-locale/texts.json). Keep the names in braces. A key that ends in ` @` and a word tells what the text means there. Texts without a translation stay English. Paired phones and browsers show the language of the computer they are connected to.

## Appearance

| Name in `appearance` | Type | Default | Purpose |
| --- | --- | --- | --- |
| `light_theme`, `dark_theme` | string | `"Nimbeam"` | Theme of light and of dark windows. `Nimbeam`, `Paper`, `High Contrast`, `Nord`, `Gruvbox`, `Solarized`, `Catppuccin` or the name of your own theme. |
| `colors.light`, `colors.dark` | object | `{}` | Replace single colors of the theme, such as `"accent": "#205bd5"`. |
| `interface_font`, `text_font`, `code_font` | string | `""` | Font family or path to a font file. An empty string uses the system font. |
| `interface_size` | integer | `13` | Interface text, 11 through 15 points. |
| `code_size` | integer | `13` | Code, 11 through 17 points. |
| `line_height` | number | `1.0` | Line distance of the conversation as a factor, 0.95 through 1.4. |
| `sidebar_width` | integer | `232` | 200 through 360 points. |
| `column_width` | integer | `720` | Widest conversation, 440 through 1440 points. |
| `corner_radius` | number | `1.0` | Corner radius as a factor, 0 through 1.5. |
| `density` | string | `"normal"` | `compact`, `normal`, `roomy`. |
| `reduce_motion` | boolean or string | `"system"` | `true`, `false` or `"system"`. |

Colors are `#rrggbb` or `#rrggbbaa`. Their names are `background`, `sidebar`, `hover`, `line`, `switch_off`, `text`, `text_hover`, `text_soft`, `text_faint`, `accent`, `bypass`, `danger`, `success`, `warning`, `added`, `removed`, `syntax_type`, `syntax_call`, `syntax_keyword`, `syntax_literal`, `syntax_number`, `switch_knob`, `shade_1`, `shade_2`, `shade_3`, `shade_4`, `shade_5`, `shade_6`, `shade_7`, `shade_8`.

Your own theme is a file `themes/<name>.json` in the data folder. `base` names the built-in theme that fills the missing colors.

```json
{
  "base": "Nord",
  "light": { "accent": "#7a3e9d" },
  "dark": { "background": "#101216", "accent": "#c792ea" }
}
```

## Pictures

| Name in `pictures` | Type | Default | Purpose |
| --- | --- | --- | --- |
| `background`, `background_dark` | string | `""` | Path to the background picture. The second one is used in dark windows. |
| `background_fit` | string | `"cover"` | `cover`, `contain`, `tile`, `center`. |
| `background_opacity` | number | `0.12` | 0 through 1. |
| `background_blur` | number | `0` | 0 through 100 points. |
| `background_area` | string | `"conversation"` | `conversation` or `window`, which includes the sidebar. |
| `welcome` | string | `""` | Picture in place of the name on the start page. |
| `welcome_text` | string | `""` | Text in place of the tagline. |
| `agents` | object | `{}` | Picture for an agent, such as `"Codex": "pictures/codex.png"`. |

Paths may start with `~` or be relative to the data folder. PNG, JPEG and WebP work everywhere, HEIC on macOS. Agent icons may also be SVG files of up to 1 MB. A picture may have up to 8192 by 8192 pixels and 64 MB.

## Shortcuts

`shortcuts` maps a command to a key, a list of keys or `""` for none. A command that is missing keeps its default.

```json
{
  "shortcuts": {
    "new_thread": "mod+n",
    "archive_thread": ["mod+shift+a", "mod+backspace"],
    "find": ""
  }
}
```

A key consists of `mod`, `cmd`, `ctrl`, `alt` or `shift` and a character or one of `enter`, `tab`, `escape`, `backspace`, `space`, `insert`, `delete`, `home`, `end`, `pageup`, `pagedown`, `left`, `right`, `up`, `down`, `f1` through `f12`. `mod` is Command on macOS and Control elsewhere.

| Command | Default | Purpose |
| --- | --- | --- |
| `new_thread` | `mod+n` | New thread |
| `search` | `mod+k` | Search threads |
| `settings` | `mod+,` | Settings |
| `toggle_sidebar` | `mod+b` | Show or hide sidebar |
| `toggle_terminal` | ``ctrl+` `` | Show or hide terminal |
| `toggle_theme` | None | Switch theme |
| `close_or_stop` | `escape` | Close, or stop the agent when pressed twice |
| `archive_thread` | `mod+shift+a` | Archive thread |
| `previous_thread` | `mod+shift+[` | Previous thread |
| `next_thread` | `mod+shift+]` | Next thread |
| `next_question` | `mod+shift+j` | Next question in another thread, oldest first |
| `allow` | `mod+shift+y` | Allow the open request, or press its main button |
| `deny` | `mod+shift+n` | Deny the open request |
| `undo` | `mod+z` | Undo |
| `settle` | None | Settle |
| `snooze` | None | Snooze |
| `stop` | None | Stop |
| `changes` | None | Changes |
| `files` | None | Folder actions |
| `copy` | `mod+c` | Copy selected text |
| `copy_last_reply` | None | Copy last reply |
| `send` | `enter`, `mod+enter` | Send |
| `new_line` | `shift+enter`, `alt+enter` | New line |
| `send_background` | `mod+alt+enter` | Send in background |
| `ask_aside` | `mod+shift+b` | Ask on the side, without a place in the conversation |
| `next_mode` | `shift+tab` | Next permission mode |
| `previous_prompt` | `up` | Previous prompt |
| `next_prompt` | `down` | Next prompt |
| `model_menu` | `mod+shift+m` | Model and effort |
| `orchestra` | None | Orchestra |
| `attach` | None | Attach files |
| `cue` | None | Cue |
| `find` | `mod+f` | Find in thread |
| `find_next` | `mod+g` | Next match |
| `find_previous` | `mod+shift+g` | Previous match |
| `open_editor` | `mod+o` | Open in editor |
| `save` | `mod+s` | Save |
| `close_file` | `mod+w` | Close file |
| `file_toolbar` | `ctrl+tab` | Focus file toolbar |
| `page_up` | `pageup` | Previous page of changes |
| `page_down` | `pagedown` | Next page of changes |
| `field_confirm` | `enter` | Confirm field or find next |
| `field_previous` | `shift+enter` | Find previous in field |
| `menu_expand` | `right` | Open submenu |
| `menu_next` | `tab` | Next control |
| `menu_previous` | `shift+tab` | Previous control |
| `menu_up` | `up` | Move up |
| `menu_down` | `down` | Move down |
| `menu_page_up` | `pageup` | Previous results |
| `menu_page_down` | `pagedown` | Next results |
| `menu_first` | `home` | First result |
| `menu_last` | `end` | Last result |
| `menu_open` | `enter` | Open result |
| `settings_general` | None | Settings / General |
| `settings_appearance` | None | Settings / Appearance |
| `settings_agents` | None | Settings / Agents |
| `settings_usage` | None | Settings / Usage |
| `settings_threads` | None | Settings / Threads |
| `settings_prompts` | None | Settings / Prompts |
| `settings_workflows` | None | Settings / Workflows |
| `settings_servers` | None | Settings / MCP servers |
| `settings_phones` | None | Settings / Devices |
| `settings_shortcuts` | None | Settings / Shortcuts |
| `settings_storage` | None | Settings / Storage |
| `settings_archive` | None | Settings / Archive |
| `settings_about` | None | Settings / About |
