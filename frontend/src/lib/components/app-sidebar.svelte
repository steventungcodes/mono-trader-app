<script lang="ts">
	import HouseIcon from '@lucide/svelte/icons/house';
	import BotIcon from '@lucide/svelte/icons/bot';
	import CandlestickChartIcon from '@lucide/svelte/icons/chart-candlestick';
	import CircleUserIcon from '@lucide/svelte/icons/circle-user';
	import LogOutIcon from '@lucide/svelte/icons/log-out';
	import TerminalIcon from '@lucide/svelte/icons/terminal';
	import UsersIcon from '@lucide/svelte/icons/users';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import * as Sidebar from '#lib/components/ui/sidebar/index.js';

	let { user }: { user: { username: string; is_admin: boolean; remote_code: boolean } } = $props();

	const sidebar = Sidebar.useSidebar();
	let error = $state('');

	const links = $derived([
		{ href: '/', label: 'Home', icon: HouseIcon },
		...(user.is_admin
			? [
					{ href: '/users', label: 'User management', icon: UsersIcon },
					{ href: '/discord-bot', label: 'Discord Bot', icon: BotIcon },
					{ href: '/trading', label: 'Trading', icon: CandlestickChartIcon }
				]
			: []),
		...(user.remote_code
			? [{ href: '/remote-code', label: 'Remote Code', icon: TerminalIcon }]
			: []),
		{ href: '/account', label: 'Account', icon: CircleUserIcon }
	]);

	async function logout() {
		error = '';
		const res = await fetch('/api/logout', { method: 'POST' }).catch(() => null);
		if (res?.ok) await goto('/login');
		else error = 'Could not log out. Please try again.';
	}
</script>

<Sidebar.Root>
	<Sidebar.Header>
		<span class="px-2 py-1 font-medium">Mono Trader</span>
	</Sidebar.Header>
	<Sidebar.Content>
		<Sidebar.Group>
			<Sidebar.GroupContent>
				<nav aria-label="Main">
					<Sidebar.Menu>
						{#each links as link (link.href)}
							<Sidebar.MenuItem>
								<Sidebar.MenuButton isActive={page.url.pathname === link.href}>
									{#snippet child({ props })}
										<a
											{...props}
											href={link.href}
											aria-current={page.url.pathname === link.href ? 'page' : undefined}
											onclick={() => sidebar.setOpenMobile(false)}
										>
											<link.icon />
											<span>{link.label}</span>
										</a>
									{/snippet}
								</Sidebar.MenuButton>
							</Sidebar.MenuItem>
						{/each}
					</Sidebar.Menu>
				</nav>
			</Sidebar.GroupContent>
		</Sidebar.Group>
	</Sidebar.Content>
	<Sidebar.Footer>
		<div class="px-2 text-sm">
			<p class="truncate font-medium">{user.username}</p>
			{#if user.is_admin}
				<p class="text-xs text-muted-foreground">Administrator</p>
			{/if}
		</div>
		{#if error}
			<p role="alert" class="px-2 text-xs text-destructive">{error}</p>
		{/if}
		<Sidebar.Menu>
			<Sidebar.MenuItem>
				<Sidebar.MenuButton onclick={logout}>
					<LogOutIcon />
					<span>Log out</span>
				</Sidebar.MenuButton>
			</Sidebar.MenuItem>
		</Sidebar.Menu>
	</Sidebar.Footer>
</Sidebar.Root>
