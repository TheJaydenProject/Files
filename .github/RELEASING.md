# Releasing Files

A tag such as `v1.2.0` starts the Release workflow (`.github/workflows/release.yml`). It builds Files, signs its programs, signs the update with the update key, checks the signatures and the size of `files.exe`, and only then publishes the GitHub Release that installed copies update from. A run that fails publishes nothing.

## One-time setup

### The update key

Installed copies take an update only if its signature checks out against the public key built into Files.

1. From `apps/desktop`, run `bunx tauri signer generate -w <a folder outside the repository>\files-update.key` and choose a password.
2. Put the text of `files-update.key.pub` in `apps/desktop/src-tauri/tauri.conf.json`, under `plugins.updater.pubkey`, and commit it. The workflow refuses to run while it's empty.
3. Add two repository secrets (**Settings › Secrets and variables › Actions**): `TAURI_SIGNING_PRIVATE_KEY`, the text of `files-update.key`, and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
4. Keep a backup of the private key somewhere safe. Without it, no installed copy can update again; everyone would have to reinstall by hand.

### Code signing

The repository variable `SIGNING` chooses how the programs are signed, and a release refuses to start until it's set:

- `signpath`: the SignPath Foundation's free certificate for open-source projects.
- `azure`: Azure Artifact Signing, a certificate in your own name for a monthly fee.
- `none`: unsigned on purpose. Windows SmartScreen warns everyone who downloads it, and Smart App Control blocks it outright.

|                         | SignPath Foundation                                                                     | Azure Artifact Signing                                                                         |
| ----------------------- | --------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Cost                    | Free for open-source projects it accepts                                                | A monthly fee                                                                                  |
| Publisher Windows shows | SignPath Foundation                                                                     | Your verified name                                                                             |
| Who can get it          | Open-source projects that meet its conditions (GPL-3.0-or-later is an accepted licence) | Individuals in the United States or Canada; organizations in more countries (Microsoft's list) |
| Each release            | Someone approves each of the three signing requests in SignPath                         | Nothing to approve                                                                             |
| Getting started         | An application the Foundation reviews                                                   | Identity validation, 1 to 30 business days                                                     |

Either way, set **Settings › Environments › release › Required reviewers** if every release should wait for your approval before anything is signed.

#### SignPath

1. Apply for the open-source plan at signpath.org.
2. In SignPath, add the predefined trusted build system _GitHub.com_ to the organization and link it to the project. Install the SignPath GitHub App on the repository.
3. Create the project and note its slug. Give it this artifact configuration, which signs every program in the zip GitHub makes of each round's files (the stub, then `files.exe`, then the installer):

   ```xml
   <?xml version="1.0" encoding="utf-8"?>
   <artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
     <zip-file>
       <pe-file path="*.exe">
         <authenticode-sign />
       </pe-file>
     </zip-file>
   </artifact-configuration>
   ```

4. Create a release signing policy and note its slug.
5. Create a CI user with submitter rights on that policy, and add its API token as the repository secret `SIGNPATH_API_TOKEN`.
6. Add the repository variables `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG` and `SIGNPATH_POLICY_SLUG`; add `SIGNPATH_CONFIGURATION_SLUG` too if the configuration above isn't the project's default. Then set `SIGNING` to `signpath`.

#### Azure Artifact Signing

1. In an Azure subscription, register the resource provider `Microsoft.CodeSigning`.
2. Create an Artifact Signing account. Note its name and its region's endpoint, such as `https://eus.codesigning.azure.net`.
3. Complete a public identity validation in the Azure portal, as an individual or an organization.
4. Create a certificate profile of the type _Public Trust_ and note its name.
5. In Microsoft Entra ID, register an app, give it a client secret, and assign it the _Artifact Signing Certificate Profile Signer_ role on the account.
6. Add the repository secrets `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` and `AZURE_TENANT_ID`, and the variables `AZURE_SIGNING_ENDPOINT`, `AZURE_SIGNING_ACCOUNT` and `AZURE_SIGNING_PROFILE`. Then set `SIGNING` to `azure`.

## Cutting a release

1. Set the new version in `apps/desktop/src-tauri/tauri.conf.json`, `apps/desktop/src-tauri/Cargo.toml` and `apps/desktop/package.json`, and commit.
2. Write `.github/release-notes/vX.Y.Z.md`. The release uses it as its description; without it, GitHub writes notes from the commits.
3. Go through the Narrator checklist below on a build of that commit, and put the results in the notes.
4. Tag the commit and push the tag: `git tag vX.Y.Z`, then `git push origin vX.Y.Z`.
5. With SignPath, approve the three signing requests as they arrive: the handoff stub, `files.exe`, then the installer.
6. Once it's published, download the installer in a browser on a PC that has never run Files, and add to the release notes whether SmartScreen warned. A new certificate has no reputation yet, so SmartScreen can warn for days or weeks until enough people have run downloads signed with it. Signing every release with the same certificate carries that reputation forward.

### Narrator checklist

Narrator reads aloud and takes over the keyboard, so this is done by hand for each release:

1. The command palette reads each command and its key.
2. The clash dialog reads both sides and the accelerators.
3. The file list reads each row's name, type, size and date, and keeps its place while scrolling.
4. Job progress is announced when a job starts and when it ends.
5. Settings controls read their labels and values.

## When a release goes wrong

A failed run publishes nothing. Fix the cause, delete the tag (and any draft release the run left), and push the tag again. For a release already published, publish a fixed version with a higher number: installed copies take it within a day. Anyone can also go back by running an older version's installer.
