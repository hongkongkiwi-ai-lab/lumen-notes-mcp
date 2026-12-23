export const LUMEN_SYNTAX_GUIDE = `# Lumen Notes Syntax & Query Reference

## Note IDs & Types
- Regular notes: arbitrary valid ID (e.g. \`1652342106359\` or \`projects/roadmap\`)
- Daily notes: ISO date \`YYYY-MM-DD\` (e.g. \`2026-12-24\`)
- Weekly notes: ISO week \`YYYY-Www\` (e.g. \`2026-W52\`)
- Template notes: frontmatter contains \`template: { name, id?, inputs? }\`

## Markdown Extensions
- Wikilinks: \`[[note-id]]\` or \`[[note-id|Display Text]]\`
- Date links: \`[[2026-12-24]]\`
- Week links: \`[[2026-W52]]\`
- Embeds: \`![[note-id]]\` (transcludes note content inline)
- Tags: \`#tag\` or hierarchical \`#parent/child/grandchild\`
- Tasks: \`- [ ] Task text\` and \`- [x] Done task\`
- Task Priority: \`!!1\` (highest), \`!!2\`, \`!!3\`
- Task Scheduling: append \`[[YYYY-MM-DD]]\` to a task line
- Footnotes: \`[^1]\` inline and \`[^1]: definition\`

## Frontmatter Keys
Standard/recognized keys:
- \`title\`, \`alias\`, \`tags: [a, b]\`, \`image\`, \`isbn\`, \`birthday\`, \`template\`
Reserved UI keys:
- \`pinned: true|false\`, \`width: fixed|full\`, \`font\`, \`updated_at\`, \`gist_id\`
Any other key is treated as a searchable custom frontmatter property.

## Query Language (\`list_notes\`, \`search_notes\`)
Combine free-text fuzzy terms with qualifiers:
- \`tag:work\` / \`tags:article,book\` (OR) / \`-tag:log\` (exclude)
- \`type:note|daily|weekly|template\`
- \`date:today\`, \`date:>=yesterday\`, \`date:2026-12-24\`, \`date:<=2026-12-31\`
- \`link:note-id\`, \`backlink:note-id\`
- \`links:>=2\`, \`backlinks:0\`, \`tasks:>=1\`, \`dates:>0\`
- \`task:open\`, \`task:completed\`, \`task:"keyword"\`
- \`has:tags\`, \`has:tasks\`, \`no:backlinks\`, \`no:isbn\`
- \`pinned:true\`
- Any frontmatter key: \`read:true\`, \`rating:>=4\`, \`author:"Andy"\`
- Sorting: \`sort:title:asc\`, \`sort:backlinks:desc,title:asc\`, \`sort:updated_at:desc\`

## Task Query Language (\`list_tasks\`)
- \`completed:false|true\`
- \`priority:1\`, \`priority:<=2\`
- \`date:today\`, \`date:<=tomorrow\`, \`date:2026-12-24\`
- \`tag:work\`, \`link:project-id\`, \`note:2026-12-24\`, \`type:daily\`
- \`has:date\`, \`has:priority\`, \`no:date\`, \`no:priority\`
- \`sort:priority:asc,date:asc\`, \`sort:note:asc\`, \`sort:completed:asc\`
`;
