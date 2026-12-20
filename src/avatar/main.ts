import { installClientLog } from '../shared/client-log';
import { mount } from 'svelte';
import Avatar from './Avatar.svelte';

installClientLog();
mount(Avatar, { target: document.getElementById('app')! });
