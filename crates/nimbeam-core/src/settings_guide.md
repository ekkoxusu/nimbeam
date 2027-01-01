# agents
Agents in use.
# accounts
Extra accounts: id (any unused number), agent, name. The user signs in under Settings → Agents.
# custom_agents
Any program that speaks the Agent Client Protocol: id (any unused number), name, command (its start command line), icon (path of a picture). Elsewhere the agent is called custom and its id, such as custom7. Add it to agents to use it.
# prefs
theme: system, light, dark
text_size: conversation text, 12 to 18
split_diff: changes side by side
folder: folder of new threads, empty for the last one
mode: permissions of new threads: readonly, ask, auto
allow_bypass: offer Bypass, only the user can turn it on
computer: agents may operate apps the user allows, only the user can turn it on
computer_browsers: they may also click and type in browsers, only the user can turn it on
send_with_cmd: Command Return sends, Return starts a new line
suggest: the agent suggests the next prompt after a turn, Tab takes it, costs a short request
editor: app for files and folders, empty for the system default
language: id of a language of the interface: en, zh-Hans or one made under languages. Empty follows the system
proxy: address for agents and Git such as socks5://127.0.0.1:7891, empty for the system, off for none
end_with_connection: agents on hosts end when the connection is lost instead of going on
folded: collapsed folders in the Timeline
folded_threads lists the IDs of threads whose forks are collapsed in the Timeline.
pins: order of pinned threads by id
confirm_delete, confirm_quit: ask first
notify_asks, notify_ends: notify when an agent asks or ends
notify_pulls: watch the pull requests of threads for failed checks and new comments
resume_after_limit: go on once by itself when the limit that stopped a turn resets
keep_awake: no sleep while agents work and the computer is plugged in
updates: look for a new version of Nimbeam every hour
badge: unread count on the Dock icon
phones: paired phones and computers may connect, only the user can turn it on
relay: they may also connect from other networks, encrypted, only the user can turn it on
relay_address: https address of an own relay, empty for the one of Nimbeam, only the user can change it
phones_choose: they may browse for a folder and turn on an agent, only the user can turn it on
archive_after: archive threads after so many days without a change, 0 for never
delete_after: delete them for good so many days after that, 0 for never
orchestra: how models are chosen for the parts: balanced (new and worth the price), best (highest score)
orchestra_auto: start the parts without waiting for Play
# choices
Default model and effort of an agent: agent, model, effort.
# favourites
Starred models: agent, model, effort.
# instructions
What every agent is told in every folder.
# languages
{"change": {"languages": {"fr": {"name": "Français", "words": {"thread": "fil"}}}}} translates all that is missing into the language with this tag and uses it. It takes about a minute, and nothing else is to do.
words keeps the terms the same everywhere. Give yours for agent, thread (a conversation), copy (a second folder of a repository), workflow, step, prompt, approval, score (a plan for several agents), part (of a score), conductor, cue (a prompt at a set time).
To change single texts: {"fr": {"texts": {"Cancel": "Annuler"}}}, "" removes a translation. Keep names in braces. " @" and what follows only tells the meaning.
prefs.language chooses a language.
# projects
Settings of a folder:
folder: absolute path
name: name in the Timeline
instructions: what agents are told here
commands: name and command for the play button
setup: command line for each new copy of the repository, NIMBEAM_ORIGIN is the original folder
agent, account, mode: for new threads. No other account is used instead
# templates
Saved prompts: name (typed after a slash), text ({input} marks the caret).
# servers
MCP servers for all agents:
name: letters, digits, - and _
command or url
env: names of environment variables for the command, never values
token: name of the variable with the bearer token for the url
off: keep it unused
# workflows
Agent runs joined on a canvas. The user picks one in the orchestra menu of the prompt box and sends a prompt.
steps:
  id, name, agent, account, model, effort
  instructions: what to do and report. A step sees the prompt, its instructions and the reports of the steps before it.
  skills: names of skills to use
  chat: first step only, go on in the session of the chat
  x, y: place, 264 apart from left to right, 96 apart from top to bottom
links:
  from, to: step ids. Steps that do not wait for each other run at the same time in copies of the project, which are merged.
  rounds: most rounds, 1 to 99, for a link back that closes a loop. The step at its end decides whether to go on.
  exact: run all rounds
  session: go on in the session of from, same agent only
  subagents: most subagents of to at the same time, 0 for none
  instructions: what to is told on this way only
# appearance
light_theme, dark_theme: Nimbeam, Paper, High Contrast, Nord, Gruvbox, Solarized, Catppuccin or an own theme
colors: light and dark, each with #rrggbb by name: background, sidebar, hover, line, switch_off, text, text_hover, text_soft, text_faint, accent, bypass, danger, success, warning, added, removed, syntax_type, syntax_call, syntax_keyword, syntax_literal, syntax_number, switch_knob, shade_1 to shade_8
interface_font, text_font, code_font: family or font file, empty for the system font
interface_size: 11 to 15
code_size: 11 to 17
line_height: 0.95 to 1.4
sidebar_width: 200 to 360
column_width: 440 to 1440
corner_radius: 0 to 1.5
density: compact, normal, roomy
reduce_motion: true, false, system
# pictures
background, background_dark: path of a picture
background_fit: cover, contain, tile, center
background_opacity: 0 to 1
background_blur: 0 to 100
background_area: conversation, window
welcome: picture on the start page
welcome_text: text on the start page
agents: picture path by agent
# shortcuts
A key, a list of keys or "" for none, by command. Keys look like mod+shift+a, mod is Command on macOS and Control elsewhere.
