<script lang="ts">
	import XIcon from '@lucide/svelte/icons/x';
	import { invalidate } from '$app/navigation';
	import { Badge } from '#lib/components/ui/badge/index.js';
	import { Button, buttonVariants } from '#lib/components/ui/button/index.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import { Label } from '#lib/components/ui/label/index.js';
	import { Switch } from '#lib/components/ui/switch/index.js';
	import * as Table from '#lib/components/ui/table/index.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let newRole = $state('');
	let error = $state('');
	let busy = $state(false);
	let reset = $state<{ username: string; password: string } | null>(null);

	async function send(method: string, path: string, body?: unknown) {
		error = '';
		busy = true;
		try {
			const res = await fetch(`/api/admin${path}`, {
				method,
				headers: body ? { 'Content-Type': 'application/json' } : undefined,
				body: body ? JSON.stringify(body) : undefined
			});
			if (!res.ok) {
				const failure = await res.json().catch(() => null);
				error = failure?.error ?? 'Something went wrong. Please try again.';
			}
			// Refresh after failures too, since the list may be out of date.
			await invalidate('/api/admin/users');
			return res.ok ? res : null;
		} catch {
			error = 'Could not reach the server. Please try again.';
			return null;
		} finally {
			busy = false;
		}
	}

	async function createRole(event: SubmitEvent) {
		event.preventDefault();
		if (await send('POST', '/roles', { name: newRole })) newRole = '';
	}

	function deleteRole(role: { id: number; name: string }) {
		const count = data.users.filter((user) => user.role_ids.includes(role.id)).length;
		const users = count === 1 ? '1 user' : `${count} users`;
		if (confirm(`Delete "${role.name}"? It will be removed from ${users}.`)) {
			send('DELETE', `/roles/${role.id}`);
		}
	}

	type User = (typeof data.users)[number];

	function setAdmin(user: User) {
		const question = user.is_admin
			? `Remove administrator access from ${user.username}?`
			: `Make ${user.username} an administrator? They will be able to manage and delete accounts.`;
		if (confirm(question)) send(user.is_admin ? 'DELETE' : 'PUT', `/users/${user.id}/admin`);
	}

	function signOut(user: User) {
		if (confirm(`Sign ${user.username} out on every device?`)) {
			send('DELETE', `/users/${user.id}/sessions`);
		}
	}

	async function resetPassword(user: User) {
		const question = `Reset the password for ${user.username}? Their current password will stop working and they will be signed out.`;
		if (!confirm(question)) return;
		reset = null;
		const res = await send('POST', `/users/${user.id}/password-reset`);
		if (res) reset = { username: user.username, password: (await res.json()).password };
	}

	function deleteUser(user: User) {
		if (confirm(`Permanently delete the account ${user.username}? This cannot be undone.`)) {
			send('DELETE', `/users/${user.id}`);
		}
	}

	function setRole(userId: number, roleId: number, assigned: boolean) {
		send(assigned ? 'PUT' : 'DELETE', `/users/${userId}/roles/${roleId}`);
	}
</script>

<svelte:head>
	<title>User management | Mono Trader</title>
</svelte:head>

<div class="grid max-w-4xl gap-8">
	<h1 class="text-lg font-medium">User management</h1>

	{#if error}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{/if}

	{#if reset}
		<div role="status" class="grid justify-items-start gap-2 rounded-lg border p-4 text-sm">
			<p>Temporary password for <strong>{reset.username}</strong>:</p>
			<code class="rounded bg-muted px-2 py-1 text-base select-all">{reset.password}</code>
			<p class="text-muted-foreground">
				It won't be shown again. Send it to them privately. They must choose a new password when they
				log in.
			</p>
			<Button variant="outline" size="sm" onclick={() => (reset = null)}>Done</Button>
		</div>
	{/if}

	<section class="flex items-center gap-3">
		<Switch
			id="signup-open"
			aria-describedby="signup-hint"
			disabled={busy}
			bind:checked={() => data.signup_open, (open) => send('PUT', '/signup', { open })}
		/>
		<div>
			<Label for="signup-open">Allow new sign ups</Label>
			<p id="signup-hint" class="text-sm text-muted-foreground">
				{data.signup_open ? 'Anyone can create an account.' : 'Nobody can create an account.'}
			</p>
		</div>
	</section>

	<section class="grid gap-3">
		<form class="flex items-end gap-2" onsubmit={createRole}>
			<div class="grid gap-2">
				<Label for="new-role">New role</Label>
				<Input id="new-role" required maxlength={32} autocomplete="off" bind:value={newRole} />
			</div>
			<Button type="submit" disabled={busy}>Create</Button>
		</form>
		{#if data.roles.length}
			<ul class="flex flex-wrap gap-2" aria-label="All roles">
				{#each data.roles as role (role.id)}
					<li>
						<Badge variant="secondary">
							{role.name}
							<button
								type="button"
								class="cursor-pointer"
								aria-label={`Delete role ${role.name}`}
								disabled={busy}
								onclick={() => deleteRole(role)}
							>
								<XIcon class="size-3" />
							</button>
						</Badge>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-muted-foreground">No roles yet. Create one to start assigning it.</p>
		{/if}
	</section>

	<section class="grid gap-3">
		<h2 class="font-medium">Users ({data.users.length})</h2>
		<Table.Root>
			<Table.Header>
				<Table.Row>
					<Table.Head>Username</Table.Head>
					<Table.Head>Joined</Table.Head>
					<Table.Head>Roles</Table.Head>
					<Table.Head><span class="sr-only">Actions</span></Table.Head>
				</Table.Row>
			</Table.Header>
			<Table.Body>
				{#each data.users as user (user.id)}
					<Table.Row>
						<Table.Cell class="font-medium">
							{user.username}
							{#if user.is_admin}
								<Badge variant="outline">Admin</Badge>
							{/if}
						</Table.Cell>
						<Table.Cell>{new Date(user.created_at * 1000).toLocaleDateString()}</Table.Cell>
						<Table.Cell class="whitespace-normal">
							<div class="flex flex-wrap gap-1">
								{#each data.roles.filter((role) => user.role_ids.includes(role.id)) as role (role.id)}
									<Badge variant="secondary">{role.name}</Badge>
								{:else}
									<span class="text-muted-foreground">None</span>
								{/each}
							</div>
						</Table.Cell>
						<Table.Cell class="text-right">
							<DropdownMenu.Root>
								<DropdownMenu.Trigger
									class={buttonVariants({ variant: 'outline', size: 'sm' })}
									aria-label={`Manage ${user.username}`}
								>
									Manage
								</DropdownMenu.Trigger>
								<DropdownMenu.Content align="end" class="w-52">
									{#if data.roles.length}
										<DropdownMenu.Group>
											<DropdownMenu.GroupHeading>Roles</DropdownMenu.GroupHeading>
											{#each data.roles as role (role.id)}
												<DropdownMenu.CheckboxItem
													disabled={busy}
													bind:checked={
														() => user.role_ids.includes(role.id),
														(assigned) => setRole(user.id, role.id, assigned)
													}
												>
													{role.name}
												</DropdownMenu.CheckboxItem>
											{/each}
										</DropdownMenu.Group>
										<DropdownMenu.Separator />
									{/if}
									<DropdownMenu.Item disabled={busy} onSelect={() => signOut(user)}>
										Sign out everywhere
									</DropdownMenu.Item>
									{#if user.id !== data.user.id}
										<DropdownMenu.Item disabled={busy} onSelect={() => resetPassword(user)}>
											Reset password
										</DropdownMenu.Item>
										<DropdownMenu.Item disabled={busy} onSelect={() => setAdmin(user)}>
											{user.is_admin ? 'Remove admin' : 'Make admin'}
										</DropdownMenu.Item>
										<DropdownMenu.Item
											variant="destructive"
											disabled={busy}
											onSelect={() => deleteUser(user)}
										>
											Delete account
										</DropdownMenu.Item>
									{/if}
								</DropdownMenu.Content>
							</DropdownMenu.Root>
						</Table.Cell>
					</Table.Row>
				{/each}
			</Table.Body>
		</Table.Root>
	</section>
</div>
