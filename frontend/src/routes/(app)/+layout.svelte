<script lang="ts">
	import AppSidebar from '#lib/components/app-sidebar.svelte';
	import * as Sidebar from '#lib/components/ui/sidebar/index.js';
	import type { LayoutProps } from './$types';

	let { data, children }: LayoutProps = $props();
</script>

<Sidebar.Provider>
	<AppSidebar user={data.user} />
	<Sidebar.Inset>
		<header class="flex h-12 items-center border-b px-4">
			<Sidebar.Trigger />
		</header>
		<div class="min-w-0 p-4">
			{@render children()}
		</div>
	</Sidebar.Inset>
</Sidebar.Provider>
