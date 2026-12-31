<script lang="ts">
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>Mono Trader</title>
</svelte:head>

<h1 class="text-lg font-medium">Welcome, {data.user.username}</h1>
